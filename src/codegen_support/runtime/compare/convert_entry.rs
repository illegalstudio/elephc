//! Purpose:
//! Emits `__rt_compare_convert_entry`, which converts a nested object entry compared with a
//! string or a number, and the walker sequence that then reads the other entry again.
//!
//! Called from:
//! - The array and object comparison walkers, between reading an entry pair and comparing it.
//!
//! Key details:
//! - PHP reads the other operand after `__toString()` or the conversion notice's error handler
//!   ran, so a by-reference element or a property they assigned is compared with its new value.
//!   The walkers hold boxed copies, so the converted value replaces the object's box and the
//!   other box is read again.
//! - A Closure or object beside an int or float becomes 1 or 1.0 after PHP's notice. An enum
//!   case converts to no number.
//! - A class with its own comparison handler, such as `GMP`'s, converts nothing here.
//! - Each walker box is published in an exception guard, so a replacement updates the slot and
//!   the guard record before the old box is released.

use crate::codegen_support::{abi, emit::Emitter, platform::Arch, try_handlers};

use super::php_compare::{emit_object_number_notice_aarch64, emit_object_number_notice_x86_64};

/// One side of an entry pair held by a walker: its frame slot operand and its guard record.
#[derive(Clone, Copy)]
pub(super) struct EntrySlot {
    pub(super) slot: &'static str,
    pub(super) record: usize,
}

/// Emits the walker sequence for one entry pair held in `left` and `right`.
///
/// `read` leaves a fresh owned box of the requested side (`true` for left) in the integer
/// result register. `prefix` makes the local labels unique within the runtime.
pub(super) fn emit_reread_after_conversion(
    emitter: &mut Emitter,
    prefix: &str,
    left: EntrySlot,
    right: EntrySlot,
    read: impl Fn(&mut Emitter, bool),
) {
    let done = format!("{prefix}_converted");
    let right_object = format!("{prefix}_right_object");
    // -- an object converts first, then the other entry is read again --
    match emitter.target.arch {
        Arch::AArch64 => {
            emitter.instruction(&format!("ldr x0, {}", left.slot));             // pass the left entry
            emitter.instruction(&format!("ldr x1, {}", right.slot));            // pass the right entry
            abi::emit_call_label(emitter, "__rt_compare_convert_entry"); // x0 = converted side, x1 = its string box
            emitter.instruction(&format!("cbz x0, {done}"));                    // nothing was converted
            emitter.instruction("cmp x0, #2");                                  // was the object on the right?
            emitter.instruction(&format!("b.eq {right_object}"));               // then the left entry is read again
            emitter.instruction("mov x0, x1");                                  // the converted value replaces the left object
        }
        Arch::X86_64 => {
            emitter.instruction(&format!("mov rdi, {}", left.slot));            // pass the left entry
            emitter.instruction(&format!("mov rsi, {}", right.slot));           // pass the right entry
            abi::emit_call_label(emitter, "__rt_compare_convert_entry"); // rax = converted side, rdx = its string box
            emitter.instruction("test rax, rax");                               // was anything converted?
            emitter.instruction(&format!("jz {done}"));                         // the entries compare as read
            emitter.instruction("cmp rax, 2");                                  // was the object on the right?
            emitter.instruction(&format!("je {right_object}"));                 // then the left entry is read again
            emitter.instruction("mov rax, rdx");                                // the converted value replaces the left object
        }
    }
    emit_replace(emitter, left);
    read(emitter, false);
    emit_replace(emitter, right);
    match emitter.target.arch {
        Arch::AArch64 => {
            emitter.instruction(&format!("b {done}"));                          // both entries are current
            emitter.label(&right_object);
            emitter.instruction("mov x0, x1");                                  // the converted value replaces the right object
        }
        Arch::X86_64 => {
            emitter.instruction(&format!("jmp {done}"));                        // both entries are current
            emitter.label(&right_object);
            emitter.instruction("mov rax, rdx");                                // the converted value replaces the right object
        }
    }
    emit_replace(emitter, right);
    read(emitter, true);
    emit_replace(emitter, left);
    emitter.label(&done);
}

/// Publishes the owned box in the integer result register as `entry`, releasing the old one.
fn emit_replace(emitter: &mut Emitter, entry: EntrySlot) {
    let result = abi::int_result_reg(emitter);
    abi::emit_store_to_sp(
        emitter,
        result,
        entry.record + try_handlers::EXCEPTION_GUARD_OWNER_OFFSET,
    );
    // -- swap the walker slot to the new box and release the old one --
    match emitter.target.arch {
        Arch::AArch64 => {
            emitter.instruction(&format!("ldr x9, {}", entry.slot));            // the box being replaced
            emitter.instruction(&format!("str x0, {}", entry.slot));            // publish the new box
            emitter.instruction("mov x0, x9");                                  // release the previous owner
        }
        Arch::X86_64 => {
            emitter.instruction(&format!("mov r10, {}", entry.slot));           // the box being replaced
            emitter.instruction(&format!("mov {}, rax", entry.slot));           // publish the new box
            emitter.instruction("mov rax, r10");                                // release the previous owner
        }
    }
    abi::emit_call_label(emitter, "__rt_decref_mixed");
}

/// Emits `__rt_compare_convert_entry` for the active target.
///
/// Input: two borrowed boxes in AArch64 `x0`/`x1`, x86_64 `rdi`/`rsi`. Output: AArch64 `x0` /
/// x86_64 `rax` = 0 without a conversion, 1 or 2 for the side whose object was converted, with
/// its string or number as an owned box in `x1` / `rdx`.
pub fn emit_compare_convert_entry(emitter: &mut Emitter) {
    emitter.blank();
    emitter.comment("--- runtime: compare_convert_entry ---");
    emitter.label_global("__rt_compare_convert_entry");
    match emitter.target.arch {
        Arch::AArch64 => emit_aarch64(emitter),
        Arch::X86_64 => emit_x86_64(emitter),
    }
}

/// Emits the AArch64 body. Frame (80 bytes): the two boxes at `[sp,#0]`, the object at
/// `[sp,#16]`, the side at `[sp,#24]`, a scratch owner at `[sp,#32]`, the number's tag at
/// `[sp,#40]`, the tag and payload converted to a number at `[sp,#48]`, `x29`/`x30` at `[sp,#64]`.
fn emit_aarch64(emitter: &mut Emitter) {
    // -- find an object beside a number or a string --
    emitter.instruction("sub sp, sp, #80");                                     // reserve the conversion frame
    emitter.instruction("stp x29, x30, [sp, #64]");                             // save frame pointer and return address
    emitter.instruction("add x29, sp, #64");                                    // establish the frame pointer
    emitter.instruction("stp x0, x1, [sp]");                                    // keep both boxes
    emitter.instruction("bl __rt_mixed_unbox");                                 // x0 = left tag, x1 = its low word
    emitter.instruction("stp x0, x1, [sp, #16]");                               // keep the left tag and low word
    emitter.instruction("ldr x0, [sp, #8]");                                    // reload the right box
    emitter.instruction("bl __rt_mixed_unbox");                                 // x0 = right tag, x1 = its low word
    emitter.instruction("ldp x9, x10, [sp, #16]");                              // recover the left tag and low word
    // -- an object or Closure beside an int or float converts to a number --
    emitter.instruction("orr x11, x0, #2");                                     // an int or float tag on the right reads as 2
    emitter.instruction("cmp x11, #2");                                         // is the right value a number?
    emitter.instruction("b.ne __rt_cce_left_number");                           // otherwise look for a number on the left
    emitter.instruction("cmp x9, #6");                                          // is the left value an object
    emitter.instruction("ccmp x9, #10, #4, ne");                                // or a Closure?
    emitter.instruction("b.ne __rt_cce_strings");                               // no number conversion applies
    emitter.instruction("stp x9, x10, [sp, #48]");                              // keep the converted tag and payload
    emitter.instruction("str x0, [sp, #40]");                                   // keep the number's tag
    emitter.instruction("mov x11, #1");                                         // the object is on the left
    emitter.instruction("b __rt_cce_number");                                   // convert it
    emitter.label("__rt_cce_left_number");
    emitter.instruction("orr x11, x9, #2");                                     // an int or float tag on the left reads as 2
    emitter.instruction("cmp x11, #2");                                         // is the left value a number?
    emitter.instruction("b.ne __rt_cce_strings");                               // no number conversion applies
    emitter.instruction("cmp x0, #6");                                          // is the right value an object
    emitter.instruction("ccmp x0, #10, #4, ne");                                // or a Closure?
    emitter.instruction("b.ne __rt_cce_none");                                  // a number converts nothing else
    emitter.instruction("stp x0, x1, [sp, #48]");                               // keep the converted tag and payload
    emitter.instruction("str x9, [sp, #40]");                                   // keep the number's tag
    emitter.instruction("mov x11, #2");                                         // the object is on the right
    emitter.label("__rt_cce_number");
    emitter.instruction("str x11, [sp, #24]");                                  // keep the side
    emitter.instruction("ldr x9, [sp, #48]");                                   // a Closure has no handler and is no enum case
    emitter.instruction("cmp x9, #10");                                         // is it a Closure?
    emitter.instruction("b.eq __rt_cce_notice");                                // then raise the notice directly
    emitter.instruction("ldr x1, [sp, #56]");                                   // the object is the low payload word
    emitter.instruction("mov x0, #6");                                          // runtime tag 6 = object
    emitter.instruction("mov x2, #0");                                          // objects use no high word
    emitter.instruction("bl __rt_mixed_from_value");                            // box it for the typed dispatcher
    emitter.instruction("mov x1, #0");                                          // the probe compares the box with itself
    abi::emit_call_label(emitter, "__rt_compare_object_dispatch");
    emitter.instruction("cmp x0, #3");                                          // three means the class has no handler
    emitter.instruction("b.ne __rt_cce_none");                                  // a handler orders the operands as they are
    emitter.instruction("ldr x0, [sp, #56]");                                   // borrow the object again
    abi::emit_call_label(emitter, "__rt_obj_is_enum");
    emitter.instruction("cbnz x0, __rt_cce_none");                              // PHP's table orders an enum case, without a notice
    emitter.label("__rt_cce_notice");
    emit_object_number_notice_aarch64(emitter, "__rt_cce", 56, 40);
    // -- the object becomes one, in the type the number had before the handler ran --
    emitter.instruction("ldr x0, [sp, #40]");                                   // int and float tags are also the result's tag
    emitter.instruction("mov x1, #1");                                          // the integer one
    emitter.instruction("cmp x0, #2");                                          // or a float?
    emitter.instruction("b.ne __rt_cce_one");                                   // keep the integer
    emitter.instruction("fmov d0, #1.0");                                       // the float one
    emitter.instruction("fmov x1, d0");                                         // as a payload word
    emitter.label("__rt_cce_one");
    emitter.instruction("mov x2, #0");                                          // numbers use no high word
    emitter.instruction("bl __rt_mixed_from_value");                            // x0 = owned number box
    emitter.instruction("mov x1, x0");                                          // return the number box
    emitter.instruction("ldr x0, [sp, #24]");                                   // and the converted side
    emitter.instruction("b __rt_cce_done");                                     // leave through the shared epilogue
    emitter.label("__rt_cce_strings");
    emitter.instruction("mov x11, #1");                                         // assume the object is on the left
    emitter.instruction("cmp x9, #6");                                          // is the left value an object
    emitter.instruction("ccmp x0, #1, #0, eq");                                 // beside a string?
    emitter.instruction("b.eq __rt_cce_object");                                // convert the left object
    emitter.instruction("mov x11, #2");                                         // otherwise try the right side
    emitter.instruction("mov x10, x1");                                         // whose object is the low word
    emitter.instruction("cmp x9, #1");                                          // is the left value a string
    emitter.instruction("ccmp x0, #6, #0, eq");                                 // beside an object?
    emitter.instruction("b.ne __rt_cce_none");                                  // no conversion applies
    // -- a class with its own comparison handler converts nothing here --
    emitter.label("__rt_cce_object");
    emitter.instruction("stp x10, x11, [sp, #16]");                             // keep the object and its side
    emitter.instruction("mov x1, x10");                                         // the object is the low payload word
    emitter.instruction("mov x0, #6");                                          // runtime tag 6 = object
    emitter.instruction("mov x2, #0");                                          // objects use no high word
    emitter.instruction("bl __rt_mixed_from_value");                            // box it for the typed dispatcher
    emitter.instruction("mov x1, #0");                                          // the probe compares the box with itself
    abi::emit_call_label(emitter, "__rt_compare_object_dispatch");
    emitter.instruction("cmp x0, #3");                                          // three means the class has no handler
    emitter.instruction("b.ne __rt_cce_none");                                  // a handler orders the operands as they are
    emitter.instruction("ldr x0, [sp, #16]");                                   // borrow the object again
    emitter.instruction("bl __rt_obj_compare_string");                          // x0 = 1 with an owned __toString result in x1/x2
    emitter.instruction("cbz x0, __rt_cce_none");                               // without __toString nothing ran
    // -- box the string the method returned and give up the raw result --
    emitter.instruction("str x1, [sp, #32]");                                   // keep the raw string
    emitter.instruction("bl __rt_mixed_from_value");                            // x0 = owned string box
    emitter.instruction("str x0, [sp, #16]");                                   // keep the box across the release
    emitter.instruction("ldr x0, [sp, #32]");                                   // reload the raw string
    emitter.instruction("bl __rt_heap_free_safe");                              // release the __toString result
    emitter.instruction("ldr x1, [sp, #16]");                                   // return the string box
    emitter.instruction("ldr x0, [sp, #24]");                                   // and the converted side
    emitter.instruction("b __rt_cce_done");                                     // leave through the shared epilogue
    emitter.label("__rt_cce_none");
    emitter.instruction("mov x0, #0");                                          // report no conversion
    emitter.label("__rt_cce_done");
    // -- restore the frame and return --
    emitter.instruction("ldp x29, x30, [sp, #64]");                             // restore frame pointer and return address
    emitter.instruction("add sp, sp, #80");                                     // release the conversion frame
    emitter.instruction("ret");                                                 // return the converted side
}

/// Emits the x86_64 body. Frame (80 bytes below `rbp`): the two boxes at `[rbp-8]`/`[rbp-16]`,
/// the object or result box at `[rbp-24]`, the side at `[rbp-32]`, a scratch owner at `[rbp-40]`,
/// the tag and payload converted to a number at `[rbp-48]`/`[rbp-56]`, the number's tag at
/// `[rbp-64]`.
fn emit_x86_64(emitter: &mut Emitter) {
    // -- find an object beside a number or a string --
    emitter.instruction("push rbp");                                            // save the caller frame pointer
    emitter.instruction("mov rbp, rsp");                                        // establish the frame pointer
    emitter.instruction("sub rsp, 80");                                         // reserve the aligned conversion frame
    emitter.instruction("mov QWORD PTR [rbp - 8], rdi");                        // keep the left box
    emitter.instruction("mov QWORD PTR [rbp - 16], rsi");                       // keep the right box
    emitter.instruction("mov rax, rdi");                                        // unbox the left entry
    emitter.instruction("call __rt_mixed_unbox");                               // rax = left tag, rdi = its low word
    emitter.instruction("mov QWORD PTR [rbp - 24], rdi");                       // keep the left low word
    emitter.instruction("mov QWORD PTR [rbp - 32], rax");                       // keep the left tag
    emitter.instruction("mov rax, QWORD PTR [rbp - 16]");                       // reload the right box
    emitter.instruction("call __rt_mixed_unbox");                               // rax = right tag, rdi = its low word
    // -- an object or Closure beside an int or float converts to a number --
    emitter.instruction("mov rcx, rax");                                        // copy the right tag
    emitter.instruction("or rcx, 2");                                           // an int or float tag reads as 2
    emitter.instruction("cmp rcx, 2");                                          // is the right value a number?
    emitter.instruction("jne __rt_cce_left_number");                            // otherwise look for a number on the left
    emitter.instruction("mov rcx, QWORD PTR [rbp - 32]");                       // the left tag
    emitter.instruction("cmp rcx, 6");                                          // is it an object?
    emitter.instruction("je __rt_cce_number_left");                             // then it converts
    emitter.instruction("cmp rcx, 10");                                         // or a Closure?
    emitter.instruction("jne __rt_cce_strings");                                // no number conversion applies
    emitter.label("__rt_cce_number_left");
    emitter.instruction("mov QWORD PTR [rbp - 48], rcx");                       // keep the converted tag
    emitter.instruction("mov rcx, QWORD PTR [rbp - 24]");                       // the left payload
    emitter.instruction("mov QWORD PTR [rbp - 56], rcx");                       // keep the converted payload
    emitter.instruction("mov QWORD PTR [rbp - 64], rax");                       // keep the number's tag
    emitter.instruction("mov QWORD PTR [rbp - 32], 1");                         // the object is on the left
    emitter.instruction("jmp __rt_cce_number");                                 // convert it
    emitter.label("__rt_cce_left_number");
    emitter.instruction("mov rcx, QWORD PTR [rbp - 32]");                       // the left tag
    emitter.instruction("or rcx, 2");                                           // an int or float tag reads as 2
    emitter.instruction("cmp rcx, 2");                                          // is the left value a number?
    emitter.instruction("jne __rt_cce_strings");                                // no number conversion applies
    emitter.instruction("cmp rax, 6");                                          // is the right value an object?
    emitter.instruction("je __rt_cce_number_right");                            // then it converts
    emitter.instruction("cmp rax, 10");                                         // or a Closure?
    emitter.instruction("jne __rt_cce_none");                                   // a number converts nothing else
    emitter.label("__rt_cce_number_right");
    emitter.instruction("mov QWORD PTR [rbp - 48], rax");                       // keep the converted tag
    emitter.instruction("mov QWORD PTR [rbp - 56], rdi");                       // keep the converted payload
    emitter.instruction("mov rcx, QWORD PTR [rbp - 32]");                       // the left tag
    emitter.instruction("mov QWORD PTR [rbp - 64], rcx");                       // keep the number's tag
    emitter.instruction("mov QWORD PTR [rbp - 32], 2");                         // the object is on the right
    emitter.label("__rt_cce_number");
    emitter.instruction("cmp QWORD PTR [rbp - 48], 10");                        // a Closure has no handler and is no enum case
    emitter.instruction("je __rt_cce_notice");                                  // then raise the notice directly
    emitter.instruction("mov rax, 6");                                          // runtime tag 6 = object
    emitter.instruction("mov rdi, QWORD PTR [rbp - 56]");                       // the object is the low payload word
    emitter.instruction("xor esi, esi");                                        // objects use no high word
    emitter.instruction("call __rt_mixed_from_value");                          // box it for the typed dispatcher
    emitter.instruction("mov rdi, rax");                                        // the helper consumes the box
    emitter.instruction("xor esi, esi");                                        // and compares it with itself
    abi::emit_call_label(emitter, "__rt_compare_object_dispatch");
    emitter.instruction("cmp rax, 3");                                          // three means the class has no handler
    emitter.instruction("jne __rt_cce_none");                                   // a handler orders the operands as they are
    emitter.instruction("mov rdi, QWORD PTR [rbp - 56]");                       // borrow the object again
    abi::emit_call_label(emitter, "__rt_obj_is_enum");
    emitter.instruction("test rax, rax");                                       // is it an enum case?
    emitter.instruction("jnz __rt_cce_none");                                   // PHP's table orders it, without a notice
    emitter.label("__rt_cce_notice");
    emit_object_number_notice_x86_64(emitter, "__rt_cce", 56, 48, 64);
    // -- the object becomes one, in the type the number had before the handler ran --
    emitter.instruction("mov rax, QWORD PTR [rbp - 64]");                       // int and float tags are also the result's tag
    emitter.instruction("mov rdi, 1");                                          // the integer one
    emitter.instruction("cmp rax, 2");                                          // or a float?
    emitter.instruction("jne __rt_cce_one");                                    // keep the integer
    emitter.instruction("movabs rdi, 0x3ff0000000000000");                      // the float one as a payload word
    emitter.label("__rt_cce_one");
    emitter.instruction("xor esi, esi");                                        // numbers use no high word
    emitter.instruction("call __rt_mixed_from_value");                          // rax = owned number box
    emitter.instruction("mov rdx, rax");                                        // return the number box
    emitter.instruction("mov rax, QWORD PTR [rbp - 32]");                       // and the converted side
    emitter.instruction("jmp __rt_cce_done");                                   // leave through the shared epilogue
    emitter.label("__rt_cce_strings");
    emitter.instruction("cmp QWORD PTR [rbp - 32], 6");                         // is the left value an object?
    emitter.instruction("jne __rt_cce_right");                                  // otherwise try the right side
    emitter.instruction("cmp rax, 1");                                          // is it beside a string?
    emitter.instruction("jne __rt_cce_none");                                   // no conversion applies
    emitter.instruction("mov QWORD PTR [rbp - 32], 1");                         // the object is on the left
    emitter.instruction("jmp __rt_cce_object");                                 // convert it
    emitter.label("__rt_cce_right");
    emitter.instruction("cmp QWORD PTR [rbp - 32], 1");                         // is the left value a string?
    emitter.instruction("jne __rt_cce_none");                                   // no conversion applies
    emitter.instruction("cmp rax, 6");                                          // is it beside an object?
    emitter.instruction("jne __rt_cce_none");                                   // no conversion applies
    emitter.instruction("mov QWORD PTR [rbp - 24], rdi");                       // the object is the right low word
    emitter.instruction("mov QWORD PTR [rbp - 32], 2");                         // the object is on the right
    // -- a class with its own comparison handler converts nothing here --
    emitter.label("__rt_cce_object");
    emitter.instruction("mov rax, 6");                                          // runtime tag 6 = object
    emitter.instruction("mov rdi, QWORD PTR [rbp - 24]");                       // the object is the low payload word
    emitter.instruction("xor esi, esi");                                        // objects use no high word
    emitter.instruction("call __rt_mixed_from_value");                          // box it for the typed dispatcher
    emitter.instruction("mov rdi, rax");                                        // the helper consumes the box
    emitter.instruction("xor esi, esi");                                        // and compares it with itself
    abi::emit_call_label(emitter, "__rt_compare_object_dispatch");
    emitter.instruction("cmp rax, 3");                                          // three means the class has no handler
    emitter.instruction("jne __rt_cce_none");                                   // a handler orders the operands as they are
    emitter.instruction("mov rdi, QWORD PTR [rbp - 24]");                       // borrow the object again
    emitter.instruction("call __rt_obj_compare_string");                        // rax = 1 with an owned __toString result in rdi/rdx
    emitter.instruction("test rax, rax");                                       // did a conversion run?
    emitter.instruction("jz __rt_cce_none");                                    // without __toString nothing ran
    // -- box the string the method returned and give up the raw result --
    emitter.instruction("mov QWORD PTR [rbp - 40], rdi");                       // keep the raw string
    emitter.instruction("mov rsi, rdx");                                        // the string length is the high word
    emitter.instruction("call __rt_mixed_from_value");                          // rax = owned string box
    emitter.instruction("mov QWORD PTR [rbp - 24], rax");                       // keep the box across the release
    emitter.instruction("mov rax, QWORD PTR [rbp - 40]");                       // reload the raw string
    emitter.instruction("call __rt_heap_free_safe");                            // release the __toString result
    emitter.instruction("mov rdx, QWORD PTR [rbp - 24]");                       // return the string box
    emitter.instruction("mov rax, QWORD PTR [rbp - 32]");                       // and the converted side
    emitter.instruction("jmp __rt_cce_done");                                   // leave through the shared epilogue
    emitter.label("__rt_cce_none");
    emitter.instruction("xor eax, eax");                                        // report no conversion
    emitter.label("__rt_cce_done");
    // -- restore the frame and return --
    emitter.instruction("leave");                                               // release the frame and restore the caller frame pointer
    emitter.instruction("ret");                                                 // return the converted side
}
