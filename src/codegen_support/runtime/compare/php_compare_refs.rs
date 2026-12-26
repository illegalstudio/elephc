//! Purpose:
//! Emits `__rt_php_compare_refs`, PHP ordering for an operand that lives in storage a
//! `__toString()` can rewrite: a global variable or a reference cell.
//!
//! Called from:
//! - The boxed ordering lowering, instead of `__rt_php_compare`, when an operand has storage.
//!
//! Key details:
//! - Inputs are the two triples of `__rt_php_compare`, then each operand's storage address or
//!   zero: AArch64 `x6`/`x7`, x86_64 `r10`/`r11`. The storage holds a boxed Mixed pointer, or,
//!   when the address has its low bit set, a statically typed string cell.
//! - `__rt_compare_storage_value` reads either kind. A string cell may have been promoted to a
//!   canonical boxed reference during the callback, so its layout is checked at the read.
//! - An internal class comparison handler, such as `GMP`'s, decides before any conversion. The
//!   dispatcher is asked to compare the object with itself, which runs no user code and
//!   answers 3 when the class has no handler.
//! - As in PHP, a string operand is read again after the object beside it ran `__toString()`,
//!   and a number after the conversion notice of the object or Closure beside it reached the
//!   error handler. Every other pair goes straight to `__rt_php_compare`.
//! - The converted string is owned here and guarded while the second comparison runs, which
//!   may convert another object and throw.

use crate::codegen_support::runtime::exceptions::guards;
use crate::codegen_support::{abi, emit::Emitter, platform::Arch};

use super::php_compare::{emit_object_number_notice_aarch64, emit_object_number_notice_x86_64};

/// Emits `__rt_php_compare_refs` for the active target.
pub(super) fn emit_php_compare_refs(emitter: &mut Emitter) {
    emitter.blank();
    emitter.comment("--- runtime: php_compare_refs ---");
    emitter.label_global("__rt_php_compare_refs");
    match emitter.target.arch {
        Arch::AArch64 => emit_aarch64(emitter),
        Arch::X86_64 => emit_x86_64(emitter),
    }
    emit_storage_value(emitter);
}

/// Emits `__rt_compare_storage_value`: takes a storage address in the integer result register
/// and returns the value it holds now as a `__rt_mixed_unbox` triple.
fn emit_storage_value(emitter: &mut Emitter) {
    emitter.blank();
    emitter.comment("--- runtime: compare_storage_value ---");
    emitter.label_global("__rt_compare_storage_value");
    match emitter.target.arch {
        Arch::AArch64 => {
            // -- an untagged address holds a box; a tagged one is a string cell --
            emitter.instruction("sub sp, sp, #32");                             // reserve the reader frame
            emitter.instruction("stp x29, x30, [sp, #16]");                     // save frame pointer and return address
            emitter.instruction("tbz x0, #0, __rt_csv_boxed");                  // an untagged address holds a Mixed box
            emitter.instruction("and x0, x0, #-2");                             // clear the string-cell mark
            emitter.instruction("str x0, [sp]");                                // keep the cell address
            emitter.instruction("bl __rt_reference_cell_canonical");            // x0 = its boxed reference, or zero
            emitter.instruction("cbnz x0, __rt_csv_unbox");                     // a promoted cell holds its value in that box
            emitter.instruction("ldr x9, [sp]");                                // recover the raw string cell
            emitter.instruction("ldp x1, x2, [x9]");                            // load its pointer and length
            emitter.instruction("mov x0, #1");                                  // runtime tag 1 = string
            emitter.instruction("b __rt_csv_done");                             // nothing to unbox
            emitter.label("__rt_csv_boxed");
            emitter.instruction("ldr x0, [x0]");                                // load the box the storage holds now
            emitter.label("__rt_csv_unbox");
            emitter.instruction("bl __rt_mixed_unbox");                         // x0/x1/x2 = its current value
            emitter.label("__rt_csv_done");
            // -- restore the frame and return --
            emitter.instruction("ldp x29, x30, [sp, #16]");                     // restore frame pointer and return address
            emitter.instruction("add sp, sp, #32");                             // release the reader frame
        }
        Arch::X86_64 => {
            // -- an untagged address holds a box; a tagged one is a string cell --
            emitter.instruction("push rbp");                                    // save the caller frame pointer
            emitter.instruction("mov rbp, rsp");                                // establish the frame pointer
            emitter.instruction("sub rsp, 16");                                 // reserve the aligned reader frame
            emitter.instruction("test rax, 1");                                 // is this a string cell?
            emitter.instruction("jz __rt_csv_boxed");                           // an untagged address holds a Mixed box
            emitter.instruction("and rax, -2");                                 // clear the string-cell mark
            emitter.instruction("mov QWORD PTR [rbp - 8], rax");                // keep the cell address
            emitter.instruction("call __rt_reference_cell_canonical");          // rax = its boxed reference, or zero
            emitter.instruction("test rax, rax");                               // was the cell promoted?
            emitter.instruction("jnz __rt_csv_unbox");                          // then its value lives in that box
            emitter.instruction("mov r10, QWORD PTR [rbp - 8]");                // recover the raw string cell
            emitter.instruction("mov rdi, QWORD PTR [r10]");                    // load its pointer
            emitter.instruction("mov rdx, QWORD PTR [r10 + 8]");                // load its length
            emitter.instruction("mov rax, 1");                                  // runtime tag 1 = string
            emitter.instruction("jmp __rt_csv_done");                           // nothing to unbox
            emitter.label("__rt_csv_boxed");
            emitter.instruction("mov rax, QWORD PTR [rax]");                    // load the box the storage holds now
            emitter.label("__rt_csv_unbox");
            emitter.instruction("call __rt_mixed_unbox");                       // rax/rdi/rdx = its current value
            emitter.label("__rt_csv_done");
            // -- restore the frame and return --
            emitter.instruction("leave");                                       // release the reader frame
        }
    }
    emitter.instruction("ret");                                                 // return the current value
}

/// Emits the AArch64 body. Frame (128 bytes): the left triple at `[sp,#0]`, the right one at
/// `[sp,#24]`, the two storage addresses at `[sp,#48]`, a guard record at `[sp,#64]`, the
/// saved result at `[sp,#96]` and `x29`/`x30` at `[sp,#112]`.
fn emit_aarch64(emitter: &mut Emitter) {
    // -- only an object beside a stored string or number needs a second read --
    emitter.instruction("cmp x0, #6");                                          // is the left operand an object
    emitter.instruction("ccmp x0, #10, #4, ne");                                // or a Closure?
    emitter.instruction("b.ne __rt_pcr_right_object");                          // otherwise try the right one
    emitter.instruction("cbz x7, __rt_pcr_compare_snapshot");                   // the right operand is a value
    emitter.instruction("cmp x0, #6");                                          // only an object
    emitter.instruction("ccmp x3, #1, #0, eq");                                 // beside a string converts to one
    emitter.instruction("b.eq __rt_pcr_convert");                               // convert first, then read it again
    emitter.instruction("cmp x3, #0");                                          // is the stored operand an int
    emitter.instruction("ccmp x3, #2, #4, ne");                                 // or a float?
    emitter.instruction("b.eq __rt_pcr_convert");                               // raise the notice first, then read it again
    emitter.label("__rt_pcr_compare_snapshot");
    emitter.instruction("b __rt_php_compare");                                  // every other pair compares its snapshot
    emitter.label("__rt_pcr_right_object");
    emitter.instruction("cmp x3, #6");                                          // is the right operand an object
    emitter.instruction("ccmp x3, #10, #4, ne");                                // or a Closure?
    emitter.instruction("b.ne __rt_pcr_compare_snapshot");                      // no conversion can run
    emitter.instruction("cbz x6, __rt_pcr_compare_snapshot");                   // the left operand is a value
    emitter.instruction("cmp x3, #6");                                          // only an object
    emitter.instruction("ccmp x0, #1, #0, eq");                                 // beside a string converts to one
    emitter.instruction("b.eq __rt_pcr_convert");                               // convert first, then read it again
    emitter.instruction("cmp x0, #0");                                          // is the stored operand an int
    emitter.instruction("ccmp x0, #2, #4, ne");                                 // or a float?
    emitter.instruction("b.ne __rt_pcr_compare_snapshot");                      // otherwise compare its snapshot

    // -- keep both triples and both storage addresses across the conversion --
    emitter.label("__rt_pcr_convert");
    emitter.instruction("sub sp, sp, #128");                                    // allocate the comparison frame
    emitter.instruction("stp x29, x30, [sp, #112]");                            // save frame pointer and return address
    emitter.instruction("add x29, sp, #112");                                   // establish the frame pointer
    emitter.instruction("stp x0, x1, [sp, #0]");                                // save the left tag and low word
    emitter.instruction("str x2, [sp, #16]");                                   // save the left high word
    emitter.instruction("stp x3, x4, [sp, #24]");                               // save the right tag and low word
    emitter.instruction("str x5, [sp, #40]");                                   // save the right high word
    emitter.instruction("stp x6, x7, [sp, #48]");                               // save both storage addresses
    emitter.instruction("cmp x0, #10");                                         // a Closure on the left has no handler
    emitter.instruction("b.eq __rt_pcr_number");                                // and converts beside a number only
    emitter.instruction("cmp x3, #10");                                         // the same on the right
    emitter.instruction("b.eq __rt_pcr_number");                                // skip the handler probe
    emitter.instruction("cmp x0, #6");                                          // which side holds the object?
    emitter.instruction("csel x0, x1, x4, eq");                                 // borrow that object
    // -- a class with its own comparison handler converts nothing here --
    emitter.instruction("mov x1, x0");                                          // the object is the low payload word
    emitter.instruction("mov x0, #6");                                          // runtime tag 6 = object
    emitter.instruction("mov x2, #0");                                          // objects use no high word
    emitter.instruction("bl __rt_mixed_from_value");                            // box it for the typed dispatcher
    emitter.instruction("mov x1, #0");                                          // the probe compares the box with itself
    abi::emit_call_label(emitter, "__rt_compare_object_dispatch");
    emitter.instruction("cmp x0, #3");                                          // three means the class has no handler
    emitter.instruction("b.ne __rt_pcr_snapshot");                              // a handler orders the operands as they are
    emitter.instruction("ldr x9, [sp, #0]");                                    // reload both tags
    emitter.instruction("ldr x10, [sp, #24]");                                  // after the probe
    emitter.instruction("cmp x9, #1");                                          // is either operand a string?
    emitter.instruction("ccmp x10, #1, #4, ne");                                // if not, the other one is a number
    emitter.instruction("b.ne __rt_pcr_number");                                // which the object converts to
    emitter.instruction("ldr x9, [sp, #0]");                                    // which side holds the object?
    emitter.instruction("cmp x9, #6");                                          // the left one?
    emitter.instruction("ldr x0, [sp, #8]");                                    // assume it is
    emitter.instruction("ldr x10, [sp, #32]");                                  // or take the right payload
    emitter.instruction("csel x0, x0, x10, eq");                                // borrow that object again
    emitter.instruction("bl __rt_obj_compare_string");                          // x0 = 1 with an owned __toString result in x1/x2
    emitter.instruction("cbz x0, __rt_pcr_snapshot");                           // without __toString nothing ran

    // -- put the string where the object was and read the other operand again --
    emitter.instruction("ldr x9, [sp, #0]");                                    // which side holds the object?
    emitter.instruction("cmp x9, #6");                                          // the left one?
    emitter.instruction("mov x9, sp");                                          // address the left triple
    emitter.instruction("add x10, sp, #24");                                    // address the right triple
    emitter.instruction("csel x11, x9, x10, eq");                               // the triple of the converted object
    emitter.instruction("stp x0, x1, [x11]");                                   // tag 1 = string, then its pointer
    emitter.instruction("str x2, [x11, #16]");                                  // and its length
    emitter.instruction("str x1, [sp, #96]");                                   // remember the converted string
    emitter.instruction("ldr x12, [sp, #56]");                                  // the right operand's storage
    emitter.instruction("ldr x13, [sp, #48]");                                  // the left operand's storage
    emitter.instruction("csel x12, x12, x13, eq");                              // the storage of the string operand
    emitter.instruction("csel x11, x10, x9, eq");                               // the triple of the string operand
    emitter.instruction("str x11, [sp, #104]");                                 // keep that triple's address across the unbox
    emitter.instruction("mov x0, x12");                                         // pass the storage address
    emitter.instruction("bl __rt_compare_storage_value");                       // x0/x1/x2 = its current value
    emitter.instruction("ldr x11, [sp, #104]");                                 // recover the string operand's triple
    emitter.instruction("stp x0, x1, [x11]");                                   // replace its tag and low word
    emitter.instruction("str x2, [x11, #16]");                                  // replace its high word

    // -- compare what the storage holds now, under a guard for the converted string --
    emitter.instruction("ldr x0, [sp, #96]");                                   // the converted string is the guarded owner
    guards::guard(emitter, 64, 0);
    emitter.instruction("ldp x0, x1, [sp, #0]");                                // reload the left tag and low word
    emitter.instruction("ldr x2, [sp, #16]");                                   // reload the left high word
    emitter.instruction("ldp x3, x4, [sp, #24]");                               // reload the right tag and low word
    emitter.instruction("ldr x5, [sp, #40]");                                   // reload the right high word
    emitter.instruction("bl __rt_php_compare");                                 // apply PHP's ordering table
    emitter.instruction("stp x0, x1, [sp, #48]");                               // keep the ordering and the unordered flag
    guards::unguard(emitter, 64, 0);
    emitter.instruction("ldr x0, [sp, #96]");                                   // reload the converted string
    emitter.instruction("bl __rt_heap_free_safe");                              // release the __toString result
    emitter.instruction("ldp x0, x1, [sp, #48]");                               // return the ordering and the unordered flag
    emitter.instruction("b __rt_pcr_done");                                     // leave through the shared epilogue

    // -- beside a number: raise the notice, then read the number the handler may have changed --
    emitter.label("__rt_pcr_number");
    emitter.instruction("ldr x9, [sp, #0]");                                    // an enum case converts to no number
    emitter.instruction("cmp x9, #6");                                          // is the object on the left?
    emitter.instruction("b.eq __rt_pcr_enum_left");                             // then check that one
    emitter.instruction("ldr x9, [sp, #24]");                                   // the right tag
    emitter.instruction("cmp x9, #6");                                          // a Closure is never an enum case
    emitter.instruction("b.ne __rt_pcr_convertible");                           // so it converts
    emitter.instruction("ldr x0, [sp, #32]");                                   // borrow the right object
    emitter.instruction("b __rt_pcr_enum_check");                               // ask for its kind
    emitter.label("__rt_pcr_enum_left");
    emitter.instruction("ldr x0, [sp, #8]");                                    // borrow the left object
    emitter.label("__rt_pcr_enum_check");
    abi::emit_call_label(emitter, "__rt_obj_is_enum");
    emitter.instruction("cbnz x0, __rt_pcr_snapshot");                          // PHP's table orders an enum case, without a notice
    emitter.label("__rt_pcr_convertible");
    emitter.instruction("ldr x9, [sp, #0]");                                    // is the number on the left?
    emitter.instruction("cmp x9, #0");                                          // an int
    emitter.instruction("ccmp x9, #2, #4, ne");                                 // or a float
    emitter.instruction("b.eq __rt_pcr_number_left");                           // then the object is on the right
    emitter.instruction("ldr x9, [sp, #24]");                                   // the object converts to the type the number had
    emitter.instruction("str x9, [sp, #104]");                                  // before the handler ran
    emit_object_number_notice_aarch64(emitter, "__rt_pcr", 8, 24);
    emitter.instruction("ldr x0, [sp, #56]");                                   // the number's storage
    emitter.instruction("bl __rt_compare_storage_value");                       // x0/x1/x2 = its current value
    emitter.instruction("stp x0, x1, [sp, #24]");                               // replace the number's tag and low word
    emitter.instruction("str x2, [sp, #40]");                                   // and its high word
    emitter.instruction("mov x10, #0");                                         // the object's triple
    emitter.instruction("b __rt_pcr_one");                                      // becomes the number one
    emitter.label("__rt_pcr_number_left");
    emitter.instruction("ldr x9, [sp, #0]");                                    // the object converts to the type the number had
    emitter.instruction("str x9, [sp, #104]");                                  // before the handler ran
    emit_object_number_notice_aarch64(emitter, "__rt_pcr", 32, 0);
    emitter.instruction("ldr x0, [sp, #48]");                                   // the number's storage
    emitter.instruction("bl __rt_compare_storage_value");                       // x0/x1/x2 = its current value
    emitter.instruction("stp x0, x1, [sp, #0]");                                // replace the number's tag and low word
    emitter.instruction("str x2, [sp, #16]");                                   // and its high word
    emitter.instruction("mov x10, #24");                                        // the object's triple
    emitter.instruction("b __rt_pcr_one");                                      // becomes the number one
    emitter.label("__rt_pcr_one");
    emitter.instruction("add x10, sp, x10");                                    // address the object's triple
    emitter.instruction("ldr x9, [sp, #104]");                                  // the numeric type to convert to
    emitter.instruction("mov x11, #1");                                         // the integer one
    emitter.instruction("cmp x9, #2");                                          // or a float?
    emitter.instruction("b.ne __rt_pcr_one_store");                             // keep the integer
    emitter.instruction("fmov d0, #1.0");                                       // the float one
    emitter.instruction("fmov x11, d0");                                        // as a payload word
    emitter.label("__rt_pcr_one_store");
    emitter.instruction("stp x9, x11, [x10]");                                  // store its tag and payload
    emitter.instruction("str xzr, [x10, #16]");                                 // numbers use no high word
    emitter.instruction("b __rt_pcr_snapshot");                                 // compare the two numbers

    // -- no conversion ran, so the snapshot is current --
    emitter.label("__rt_pcr_snapshot");
    emitter.instruction("ldp x0, x1, [sp, #0]");                                // reload the left tag and low word
    emitter.instruction("ldr x2, [sp, #16]");                                   // reload the left high word
    emitter.instruction("ldp x3, x4, [sp, #24]");                               // reload the right tag and low word
    emitter.instruction("ldr x5, [sp, #40]");                                   // reload the right high word
    emitter.instruction("bl __rt_php_compare");                                 // apply PHP's ordering table
    emitter.label("__rt_pcr_done");
    // -- restore the frame and return --
    emitter.instruction("ldp x29, x30, [sp, #112]");                            // restore frame pointer and return address
    emitter.instruction("add sp, sp, #128");                                    // release the comparison frame
    emitter.instruction("ret");                                                 // return the ordering
}

/// Emits the x86_64 body. Frame (128 bytes below `rbp`): the left triple from `[rbp-24]`, the
/// right one from `[rbp-48]`, the storage addresses at `[rbp-56]`/`[rbp-64]`, a guard record
/// at `[rbp-112]`, the converted string at `[rbp-120]`.
fn emit_x86_64(emitter: &mut Emitter) {
    // -- only an object beside a stored string or number needs a second read --
    emitter.instruction("cmp rdi, 6");                                          // is the left operand an object?
    emitter.instruction("je __rt_pcr_left_object");                             // then look at the right one
    emitter.instruction("cmp rdi, 10");                                         // is the left operand a Closure?
    emitter.instruction("jne __rt_pcr_right_object");                           // otherwise try the right one
    emitter.instruction("jmp __rt_pcr_left_number");                            // a Closure converts beside a number only
    emitter.label("__rt_pcr_left_object");
    emitter.instruction("cmp rcx, 1");                                          // is the right operand a string?
    emitter.instruction("jne __rt_pcr_left_number");                            // otherwise it may be a number
    emitter.instruction("test r11, r11");                                       // does it live in rewritable storage?
    emitter.instruction("jnz __rt_pcr_convert");                                // convert first, then read it again
    emitter.instruction("jmp __rt_php_compare");                                // otherwise compare its snapshot
    emitter.label("__rt_pcr_left_number");
    emitter.instruction("test r11, r11");                                       // does the right operand live in rewritable storage?
    emitter.instruction("jz __rt_php_compare");                                 // otherwise compare its snapshot
    emitter.instruction("cmp rcx, 0");                                          // is it an int?
    emitter.instruction("je __rt_pcr_convert");                                 // raise the notice first, then read it again
    emitter.instruction("cmp rcx, 2");                                          // or a float?
    emitter.instruction("je __rt_pcr_convert");                                 // the same
    emitter.instruction("jmp __rt_php_compare");                                // no conversion can run
    emitter.label("__rt_pcr_right_object");
    emitter.instruction("cmp rcx, 6");                                          // is the right operand an object?
    emitter.instruction("je __rt_pcr_right_is_object");                         // then look at the left one
    emitter.instruction("cmp rcx, 10");                                         // is the right operand a Closure?
    emitter.instruction("jne __rt_php_compare");                                // no conversion can run
    emitter.instruction("jmp __rt_pcr_right_number");                           // a Closure converts beside a number only
    emitter.label("__rt_pcr_right_is_object");
    emitter.instruction("cmp rdi, 1");                                          // is the left operand a string?
    emitter.instruction("jne __rt_pcr_right_number");                           // otherwise it may be a number
    emitter.instruction("test r10, r10");                                       // does it live in rewritable storage?
    emitter.instruction("jz __rt_php_compare");                                 // otherwise compare its snapshot
    emitter.instruction("jmp __rt_pcr_convert");                                // convert first, then read it again
    emitter.label("__rt_pcr_right_number");
    emitter.instruction("test r10, r10");                                       // does the left operand live in rewritable storage?
    emitter.instruction("jz __rt_php_compare");                                 // otherwise compare its snapshot
    emitter.instruction("cmp rdi, 0");                                          // is it an int?
    emitter.instruction("je __rt_pcr_convert");                                 // raise the notice first, then read it again
    emitter.instruction("cmp rdi, 2");                                          // or a float?
    emitter.instruction("jne __rt_php_compare");                                // no conversion can run

    // -- keep both triples and both storage addresses across the conversion --
    emitter.label("__rt_pcr_convert");
    emitter.instruction("push rbp");                                            // save the caller frame pointer
    emitter.instruction("mov rbp, rsp");                                        // establish the frame pointer
    emitter.instruction("sub rsp, 128");                                        // allocate the aligned comparison frame
    emitter.instruction("mov QWORD PTR [rbp - 24], rdi");                       // save the left tag
    emitter.instruction("mov QWORD PTR [rbp - 16], rsi");                       // save the left low word
    emitter.instruction("mov QWORD PTR [rbp - 8], rdx");                        // save the left high word
    emitter.instruction("mov QWORD PTR [rbp - 48], rcx");                       // save the right tag
    emitter.instruction("mov QWORD PTR [rbp - 40], r8");                        // save the right low word
    emitter.instruction("mov QWORD PTR [rbp - 32], r9");                        // save the right high word
    emitter.instruction("mov QWORD PTR [rbp - 56], r10");                       // save the left storage address
    emitter.instruction("mov QWORD PTR [rbp - 64], r11");                       // save the right storage address
    emitter.instruction("cmp rdi, 10");                                         // a Closure on the left has no handler
    emitter.instruction("je __rt_pcr_number");                                  // and converts beside a number only
    emitter.instruction("cmp rcx, 10");                                         // the same on the right
    emitter.instruction("je __rt_pcr_number");                                  // skip the handler probe
    emitter.instruction("cmp rdi, 6");                                          // which side holds the object?
    emitter.instruction("mov rdi, rsi");                                        // assume the left one
    emitter.instruction("cmovne rdi, r8");                                      // borrow the right one instead
    // -- a class with its own comparison handler converts nothing here --
    emitter.instruction("mov QWORD PTR [rbp - 72], rdi");                       // keep the object across the dispatch
    emitter.instruction("mov rax, 6");                                          // runtime tag 6 = object
    emitter.instruction("xor esi, esi");                                        // objects use no high word
    emitter.instruction("call __rt_mixed_from_value");                          // box it for the typed dispatcher
    emitter.instruction("mov rdi, rax");                                        // the helper consumes the box
    emitter.instruction("xor esi, esi");                                        // and compares it with itself
    abi::emit_call_label(emitter, "__rt_compare_object_dispatch");
    emitter.instruction("cmp rax, 3");                                          // three means the class has no handler
    emitter.instruction("jne __rt_pcr_snapshot");                               // a handler orders the operands as they are
    emitter.instruction("cmp QWORD PTR [rbp - 24], 1");                         // is the left operand a string?
    emitter.instruction("je __rt_pcr_string");                                  // then convert the right object
    emitter.instruction("cmp QWORD PTR [rbp - 48], 1");                         // is the right one?
    emitter.instruction("jne __rt_pcr_number");                                 // if not, the other operand is a number
    emitter.label("__rt_pcr_string");
    emitter.instruction("mov rdi, QWORD PTR [rbp - 72]");                       // borrow the object again
    emitter.instruction("call __rt_obj_compare_string");                        // rax = 1 with an owned __toString result in rdi/rdx
    emitter.instruction("test rax, rax");                                       // did a conversion run?
    emitter.instruction("jz __rt_pcr_snapshot");                                // without __toString nothing ran

    // -- put the string where the object was and read the other operand again --
    emitter.instruction("lea r8, [rbp - 24]");                                  // address the left triple
    emitter.instruction("lea r9, [rbp - 48]");                                  // address the right triple
    emitter.instruction("mov r10, QWORD PTR [rbp - 64]");                       // the right operand's storage
    emitter.instruction("cmp QWORD PTR [rbp - 24], 6");                         // is the object on the left?
    emitter.instruction("je __rt_pcr_sides");                                   // the string operand is then on the right
    emitter.instruction("xchg r8, r9");                                         // otherwise the object is on the right
    emitter.instruction("mov r10, QWORD PTR [rbp - 56]");                       // and the string's storage on the left
    emitter.label("__rt_pcr_sides");
    emitter.instruction("mov QWORD PTR [r8], rax");                             // tag 1 = string for the converted object
    emitter.instruction("mov QWORD PTR [r8 + 8], rdi");                         // its pointer
    emitter.instruction("mov QWORD PTR [r8 + 16], rdx");                        // and its length
    emitter.instruction("mov QWORD PTR [rbp - 120], rdi");                      // remember the converted string
    emitter.instruction("mov QWORD PTR [rbp - 56], r9");                        // keep the string operand's triple across the unbox
    emitter.instruction("mov rax, r10");                                        // pass the storage address
    emitter.instruction("call __rt_compare_storage_value");                     // rax/rdi/rdx = its current value
    emitter.instruction("mov r9, QWORD PTR [rbp - 56]");                        // recover the string operand's triple
    emitter.instruction("mov QWORD PTR [r9], rax");                             // replace its tag
    emitter.instruction("mov QWORD PTR [r9 + 8], rdi");                         // replace its low word
    emitter.instruction("mov QWORD PTR [r9 + 16], rdx");                        // replace its high word

    // -- compare what the storage holds now, under a guard for the converted string --
    emitter.instruction("mov rax, QWORD PTR [rbp - 120]");                      // the converted string is the guarded owner
    guards::guard(emitter, 0, 112);
    emitter.instruction("mov rdi, QWORD PTR [rbp - 24]");                       // reload the left tag
    emitter.instruction("mov rsi, QWORD PTR [rbp - 16]");                       // reload the left low word
    emitter.instruction("mov rdx, QWORD PTR [rbp - 8]");                        // reload the left high word
    emitter.instruction("mov rcx, QWORD PTR [rbp - 48]");                       // reload the right tag
    emitter.instruction("mov r8, QWORD PTR [rbp - 40]");                        // reload the right low word
    emitter.instruction("mov r9, QWORD PTR [rbp - 32]");                        // reload the right high word
    emitter.instruction("call __rt_php_compare");                               // apply PHP's ordering table
    emitter.instruction("mov QWORD PTR [rbp - 56], rax");                       // keep the ordering
    emitter.instruction("mov QWORD PTR [rbp - 64], rdx");                       // keep the unordered flag
    guards::unguard(emitter, 0, 112);
    emitter.instruction("mov rax, QWORD PTR [rbp - 120]");                      // reload the converted string
    emitter.instruction("call __rt_heap_free_safe");                            // release the __toString result
    emitter.instruction("mov rax, QWORD PTR [rbp - 56]");                       // return the ordering
    emitter.instruction("mov rdx, QWORD PTR [rbp - 64]");                       // and the unordered flag
    emitter.instruction("jmp __rt_pcr_done");                                   // leave through the shared epilogue

    // -- beside a number: raise the notice, then read the number the handler may have changed --
    emitter.label("__rt_pcr_number");
    emitter.instruction("mov rdi, QWORD PTR [rbp - 16]");                       // an enum case converts to no number: borrow the left payload
    emitter.instruction("cmp QWORD PTR [rbp - 24], 6");                         // is the object on the left?
    emitter.instruction("je __rt_pcr_enum_check");                              // then check that one
    emitter.instruction("mov rdi, QWORD PTR [rbp - 40]");                       // borrow the right payload
    emitter.instruction("cmp QWORD PTR [rbp - 48], 6");                         // a Closure is never an enum case
    emitter.instruction("jne __rt_pcr_convertible");                            // so it converts
    emitter.label("__rt_pcr_enum_check");
    abi::emit_call_label(emitter, "__rt_obj_is_enum");
    emitter.instruction("test rax, rax");                                       // is it an enum case?
    emitter.instruction("jnz __rt_pcr_snapshot");                               // PHP's table orders it, without a notice
    emitter.label("__rt_pcr_convertible");
    emitter.instruction("cmp QWORD PTR [rbp - 24], 0");                         // is an int on the left?
    emitter.instruction("je __rt_pcr_number_left");                             // then the object is on the right
    emitter.instruction("cmp QWORD PTR [rbp - 24], 2");                         // or a float?
    emitter.instruction("je __rt_pcr_number_left");                             // the same
    emitter.instruction("mov rax, QWORD PTR [rbp - 48]");                       // the object converts to the type the number had
    emitter.instruction("mov QWORD PTR [rbp - 120], rax");                      // before the handler ran
    emit_object_number_notice_x86_64(emitter, "__rt_pcr", 16, 24, 48);
    emitter.instruction("mov rax, QWORD PTR [rbp - 64]");                       // the number's storage
    emitter.instruction("call __rt_compare_storage_value");                     // rax/rdi/rdx = its current value
    emitter.instruction("mov QWORD PTR [rbp - 48], rax");                       // replace the number's tag
    emitter.instruction("mov QWORD PTR [rbp - 40], rdi");                       // its low word
    emitter.instruction("mov QWORD PTR [rbp - 32], rdx");                       // and its high word
    emitter.instruction("lea r8, [rbp - 24]");                                  // the object's triple
    emitter.instruction("jmp __rt_pcr_one");                                    // becomes the number one
    emitter.label("__rt_pcr_number_left");
    emitter.instruction("mov rax, QWORD PTR [rbp - 24]");                       // the object converts to the type the number had
    emitter.instruction("mov QWORD PTR [rbp - 120], rax");                      // before the handler ran
    emit_object_number_notice_x86_64(emitter, "__rt_pcr", 40, 48, 24);
    emitter.instruction("mov rax, QWORD PTR [rbp - 56]");                       // the number's storage
    emitter.instruction("call __rt_compare_storage_value");                     // rax/rdi/rdx = its current value
    emitter.instruction("mov QWORD PTR [rbp - 24], rax");                       // replace the number's tag
    emitter.instruction("mov QWORD PTR [rbp - 16], rdi");                       // its low word
    emitter.instruction("mov QWORD PTR [rbp - 8], rdx");                        // and its high word
    emitter.instruction("lea r8, [rbp - 48]");                                  // the object's triple
    emitter.instruction("jmp __rt_pcr_one");                                    // becomes the number one
    emitter.label("__rt_pcr_one");
    emitter.instruction("mov r9, QWORD PTR [rbp - 120]");                       // the numeric type to convert to
    emitter.instruction("mov rax, 1");                                          // the integer one
    emitter.instruction("cmp r9, 2");                                           // or a float?
    emitter.instruction("jne __rt_pcr_one_store");                              // keep the integer
    emitter.instruction("movabs rax, 0x3ff0000000000000");                      // the float one
    emitter.label("__rt_pcr_one_store");
    emitter.instruction("mov QWORD PTR [r8], r9");                              // store its tag
    emitter.instruction("mov QWORD PTR [r8 + 8], rax");                         // its payload
    emitter.instruction("mov QWORD PTR [r8 + 16], 0");                          // numbers use no high word
    emitter.instruction("jmp __rt_pcr_snapshot");                               // compare the two numbers

    // -- no conversion ran, so the snapshot is current --
    emitter.label("__rt_pcr_snapshot");
    emitter.instruction("mov rdi, QWORD PTR [rbp - 24]");                       // reload the left tag
    emitter.instruction("mov rsi, QWORD PTR [rbp - 16]");                       // reload the left low word
    emitter.instruction("mov rdx, QWORD PTR [rbp - 8]");                        // reload the left high word
    emitter.instruction("mov rcx, QWORD PTR [rbp - 48]");                       // reload the right tag
    emitter.instruction("mov r8, QWORD PTR [rbp - 40]");                        // reload the right low word
    emitter.instruction("mov r9, QWORD PTR [rbp - 32]");                        // reload the right high word
    emitter.instruction("call __rt_php_compare");                               // apply PHP's ordering table
    emitter.label("__rt_pcr_done");
    // -- restore the frame and return --
    emitter.instruction("leave");                                               // release the frame and restore the caller frame pointer
    emitter.instruction("ret");                                                 // return the ordering
}
