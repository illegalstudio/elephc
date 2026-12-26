//! Purpose:
//! Binds the values an `R:` back-reference names to managed reference cells, so both
//! places share one PHP reference after `unserialize()`.
//!
//! Called from:
//! - The target-specific recursive decoders, for every child of an array or object.
//! - `__rt_obj_store_prop`, when the value to store is a reference cell.
//!
//! Key details:
//! - The preflight marks each `R:` target in `_unser_values` with the value 1. Only those
//!   values get a cell; every other value is decoded as before.
//! - The cell is published before the value is parsed, so `R:` inside it resolves to it.
//! - `_unser_homes` records the container and key of each cell's value: PHP fails an `R:`
//!   that names the place it is being stored in, which only a repeated key can produce.
//! - The registry owns one cell reference until the context completes; each container
//!   that binds the cell takes its own.

use crate::codegen_support::runtime::property_ref_cells::PROPERTY_REFERENCE_CELL_FLAG;
use crate::codegen_support::sentinels::{
    SERPROP_MIXED_REFERENCE_PROPERTY_FLAG, SERPROP_REFERENCE_PROPERTY_FLAG,
};
use crate::codegen_support::{abi, emit::Emitter, platform::Arch};

/// Emits `__rt_unser_at_slot`, `__rt_unser_publish_object` and `__rt_unser_prop_cell`.
pub(super) fn emit(emitter: &mut Emitter) {
    super::constrained_cell::emit(emitter);
    match emitter.target.arch {
        Arch::AArch64 => {
            emit_at_slot_aarch64(emitter);
            emit_publish_object_aarch64(emitter);
            emit_prop_cell_aarch64(emitter);
        }
        Arch::X86_64 => {
            emit_at_slot_x86_64(emitter);
            emit_publish_object_x86_64(emitter);
            emit_prop_cell_x86_64(emitter);
        }
    }
}

/// Emits the AArch64 child decoder that returns a reference cell for shared values.
///
/// Takes `__rt_unser_at`'s arguments, plus the key this value is stored under (x3, x4) and
/// its container's index (x5), and returns its results, except that x0 is the
/// reference cell, with a reference for the caller, when the child is part of a set.
fn emit_at_slot_aarch64(emitter: &mut Emitter) {
    emitter.blank();
    emitter.comment("--- runtime: unserialize child value or shared reference ---");
    emitter.label_global("__rt_unser_at_slot");
    abi::emit_load_symbol_to_reg(emitter, "x9", "_unser_keeps_values", 0);
    emitter.instruction("cbz x9, __rt_unser_at_slot_direct");                   // no R: anywhere: decode as usual
    emitter.instruction("cmp x1, x2");                                          // is there a byte to inspect?
    emitter.instruction("b.ge __rt_unser_at_slot_direct");                      // the decoder reports the truncation
    emitter.instruction("ldrb w9, [x0, x1]");                                   // leading type byte of the child
    emitter.instruction("cmp w9, #114");                                        // lowercase r is object identity, not a reference
    emitter.instruction("b.eq __rt_unser_at_slot_direct");                      // decode it as usual
    emitter.instruction("sub sp, sp, #96");                                     // arguments, destination, index, cell and frame record
    emitter.instruction("stp x29, x30, [sp, #80]");                             // save the frame pointer and return address
    emitter.instruction("add x29, sp, #80");                                    // establish the frame
    emitter.instruction("stp x0, x1, [sp]");                                    // keep the base and position
    emitter.instruction("str x2, [sp, #16]");                                   // keep the end
    emitter.instruction("stp x3, x4, [sp, #56]");                               // keep the key this value is stored under
    emitter.instruction("str x5, [sp, #72]");                                   // keep the index of its container
    emitter.instruction("cmp w9, #82");                                         // does the child name an earlier value?
    emitter.instruction("b.eq __rt_unser_at_slot_ref");                         // share its cell when it has one

    // -- a new value: give it a cell when a later R: names it --
    abi::emit_load_symbol_to_reg(emitter, "x10", "_unser_count", 0);
    abi::emit_symbol_address(emitter, "x11", "_unser_cap");
    emitter.instruction("ldr x11, [x11]");                                      // registry capacity
    emitter.instruction("cmp x10, x11");                                        // is this value's index inside the registry?
    emitter.instruction("b.hs __rt_unser_at_slot_plain");                       // an unnumbered root or overflow value has no slot
    emitter.instruction("str x10, [sp, #24]");                                  // keep the index
    // -- remember where this value lives, so an R: cannot name its own destination --
    abi::emit_symbol_address(emitter, "x11", "_unser_homes_ptr");
    emitter.instruction("ldr x11, [x11]");                                      // current homes buffer
    emitter.instruction("add x11, x11, x10, lsl #5");                           // home record of this index
    emitter.instruction("ldr x12, [sp]");                                       // input the container was read from
    emitter.instruction("ldr x13, [sp, #72]");                                  // container index
    emitter.instruction("stp x12, x13, [x11]");                                 // record the container
    emitter.instruction("ldp x12, x13, [sp, #56]");                             // key words
    emitter.instruction("stp x12, x13, [x11, #16]");                            // record the key
    emitter.instruction("bl __rt_unser_cell_new");                              // allocate a cell that can take a property type
    emitter.instruction("str x0, [sp, #32]");                                   // keep the cell
    emitter.instruction("bl __rt_unserialize_defer_data");                      // the registry owns the first reference
    emitter.instruction("ldr x9, [sp, #32]");                                   // reload the cell
    abi::emit_store_reg_to_symbol(emitter, "x9", "_unser_ref_pending", 0);
    emitter.instruction("ldp x0, x1, [sp]");                                    // reload the base and position
    emitter.instruction("ldr x2, [sp, #16]");                                   // reload the end
    emitter.instruction("bl __rt_unser_at");                                    // decode the value, which publishes the cell
    emitter.instruction("cbz x0, __rt_unser_at_slot_out");                      // a failed child fails the container
    emitter.instruction("str x1, [sp, #8]");                                    // keep the new position
    emitter.instruction("ldr x9, [sp, #32]");                                   // reload the cell
    emitter.instruction("ldr x10, [x9]");                                       // an object publishes itself into the cell before its properties
    emitter.instruction("cbnz x10, __rt_unser_at_slot_held");                   // then the cell already holds its value
    emitter.instruction("str x0, [x9]");                                        // the cell takes ownership of the value
    emitter.instruction("b __rt_unser_at_slot_register");                       // publish the cell
    emitter.label("__rt_unser_at_slot_held");
    emitter.instruction("bl __rt_decref_mixed");                                // drop the decoder's reference to the object box
    emitter.instruction("ldr x9, [sp, #32]");                                   // reload the cell
    emitter.label("__rt_unser_at_slot_register");
    emitter.instruction("ldr x10, [sp, #24]");                                  // reload the index
    abi::emit_symbol_address(emitter, "x11", "_unser_values_ptr");
    emitter.instruction("ldr x11, [x11]");                                      // current values buffer
    emitter.instruction("str x9, [x11, x10, lsl #3]");                          // later references resolve to the cell
    emitter.instruction("mov x0, x9");                                          // the container takes its own reference
    emitter.instruction("bl __rt_incref");                                      // count the container's owner
    emitter.instruction("ldr x0, [sp, #32]");                                   // return the cell
    emitter.instruction("ldr x1, [sp, #8]");                                    // and the new position
    emitter.instruction("b __rt_unser_at_slot_out");                            // done

    // -- R:N; share the cell of value N when it has one --
    emitter.label("__rt_unser_at_slot_ref");
    emitter.instruction("add x10, x0, x1");                                     // address of the R
    emitter.instruction("add x10, x10, #2");                                    // skip the marker and colon
    emitter.instruction("mov x11, #0");                                         // index accumulator
    emitter.instruction("mov x13, #10");                                        // decimal base
    emitter.label("__rt_unser_at_slot_digit");
    emitter.instruction("ldrb w9, [x10]");                                      // next byte
    emitter.instruction("sub w9, w9, #48");                                     // digit value
    emitter.instruction("cmp w9, #9");                                          // is it still a digit?
    emitter.instruction("b.hi __rt_unser_at_slot_index");                       // the semicolon ends the index
    emitter.instruction("mul x11, x11, x13");                                   // shift the accumulator
    emitter.instruction("add x11, x11, x9");                                    // add the digit
    emitter.instruction("add x10, x10, #1");                                    // advance
    emitter.instruction("b __rt_unser_at_slot_digit");                          // continue
    emitter.label("__rt_unser_at_slot_index");
    emitter.instruction("cbz x11, __rt_unser_at_slot_plain");                   // index 0 is the decoder's failure
    abi::emit_load_symbol_to_reg(emitter, "x9", "_unser_count", 0);
    emitter.instruction("cmp x11, x9");                                         // does the index name a parsed value?
    emitter.instruction("b.gt __rt_unser_at_slot_plain");                       // let the decoder reject it
    emitter.instruction("sub x12, x11, #1");                                    // zero-based slot
    abi::emit_symbol_address(emitter, "x9", "_unser_cap");
    emitter.instruction("ldr x9, [x9]");                                        // registry capacity
    emitter.instruction("cmp x12, x9");                                         // is it inside the registry?
    emitter.instruction("b.hs __rt_unser_at_slot_plain");                       // no slot to share
    abi::emit_symbol_address(emitter, "x9", "_unser_values_ptr");
    emitter.instruction("ldr x9, [x9]");                                        // current values buffer
    emitter.instruction("ldr x0, [x9, x12, lsl #3]");                           // the registered box or cell
    emitter.instruction("cmp x0, #1");                                          // is anything published?
    emitter.instruction("b.ls __rt_unser_at_slot_plain");                       // no: the decoder handles it
    emitter.instruction("str x10, [sp, #40]");                                  // keep the semicolon address
    emitter.instruction("str x12, [sp, #24]");                                  // keep the named slot
    emitter.instruction("mov x1, x12");                                         // the named index
    emitter.instruction("bl __rt_unser_resolve");                               // read its place
    emitter.instruction("ldr x10, [sp, #40]");                                  // reload the semicolon address
    emitter.instruction("ldr x12, [sp, #24]");                                  // reload the named slot
    emitter.instruction("ldrb w9, [x0, #-8]");                                  // heap kind of the registry entry
    emitter.instruction("cmp w9, #8");                                          // only a reference cell can be shared
    emitter.instruction("b.ne __rt_unser_at_slot_plain");                       // otherwise the decoder copies it

    // -- PHP rejects an R: naming the very place it is being stored in (a repeated key) --
    abi::emit_symbol_address(emitter, "x9", "_unser_homes_ptr");
    emitter.instruction("ldr x9, [x9]");                                        // current homes buffer
    emitter.instruction("add x9, x9, x12, lsl #5");                             // home record of the named value
    emitter.instruction("ldp x11, x13, [x9]");                                  // its input and container
    emitter.instruction("ldr x14, [sp]");                                       // current input
    emitter.instruction("cmp x11, x14");                                        // same input?
    emitter.instruction("b.ne __rt_unser_at_slot_share");                       // no: a different place
    emitter.instruction("ldr x14, [sp, #72]");                                  // current container
    emitter.instruction("cmp x13, x14");                                        // same container?
    emitter.instruction("b.ne __rt_unser_at_slot_share");                       // no: a different place
    emitter.instruction("str x0, [sp, #32]");                                   // keep the cell across the key comparison
    emitter.instruction("str x10, [sp, #40]");                                  // keep the semicolon address
    emitter.instruction("ldp x1, x2, [x9, #16]");                               // key of the named value
    emitter.instruction("ldp x3, x4, [sp, #56]");                               // key being stored
    emitter.instruction("bl __rt_hash_key_eq");                                 // same key?
    emitter.instruction("cbnz x0, __rt_unser_at_slot_self");                    // a value cannot reference itself
    emitter.instruction("ldr x0, [sp, #32]");                                   // reload the cell
    emitter.instruction("ldr x10, [sp, #40]");                                  // reload the semicolon address
    emitter.label("__rt_unser_at_slot_share");
    emitter.instruction("str x0, [sp, #32]");                                   // keep the cell
    emitter.instruction("ldr x9, [sp]");                                        // source base
    emitter.instruction("sub x10, x10, x9");                                    // offset of the semicolon
    emitter.instruction("add x10, x10, #1");                                    // step past it
    emitter.instruction("str x10, [sp, #8]");                                   // keep the new position
    emitter.instruction("bl __rt_incref");                                      // the container takes its own reference
    emitter.instruction("ldr x0, [sp, #32]");                                   // return the cell
    emitter.instruction("ldr x1, [sp, #8]");                                    // and the new position
    emitter.label("__rt_unser_at_slot_out");
    emitter.instruction("ldp x29, x30, [sp, #80]");                             // restore the frame pointer and return address
    emitter.instruction("add sp, sp, #96");                                     // release the frame
    emitter.instruction("ret");                                                 // return x0=box or cell, x1=newpos
    emitter.label("__rt_unser_at_slot_self");
    emitter.instruction("mov x0, #0");                                          // fail like PHP
    emitter.instruction("b __rt_unser_at_slot_out");                            // release the frame
    emitter.label("__rt_unser_at_slot_plain");
    emitter.instruction("ldp x0, x1, [sp]");                                    // reload the base and position
    emitter.instruction("ldr x2, [sp, #16]");                                   // reload the end
    emitter.instruction("ldp x29, x30, [sp, #80]");                             // restore the frame pointer and return address
    emitter.instruction("add sp, sp, #96");                                     // release the frame
    emitter.instruction("b __rt_unser_at");                                     // tail-call the ordinary decoder
    emitter.label("__rt_unser_at_slot_direct");
    emitter.instruction("b __rt_unser_at");                                     // a conditional branch cannot leave this atom on Mach-O
}

/// Emits the x86_64 child decoder that returns a reference cell for shared values.
///
/// SysV counterpart of [`emit_at_slot_aarch64`]: rax is the box or cell, rdx the position.
fn emit_at_slot_x86_64(emitter: &mut Emitter) {
    emitter.blank();
    emitter.comment("--- runtime: unserialize child value or shared reference ---");
    emitter.label_global("__rt_unser_at_slot");
    abi::emit_load_symbol_to_reg(emitter, "r10", "_unser_keeps_values", 0);
    emitter.instruction("test r10, r10");                                       // did the preflight meet an R:?
    emitter.instruction("jz __rt_unser_at");                                    // no: decode as usual
    emitter.instruction("cmp rsi, rdx");                                        // is there a byte to inspect?
    emitter.instruction("jge __rt_unser_at");                                   // the decoder reports the truncation
    emitter.instruction("movzx r10d, BYTE PTR [rdi + rsi]");                    // leading type byte of the child
    emitter.instruction("cmp r10d, 114");                                       // lowercase r is object identity, not a reference
    emitter.instruction("je __rt_unser_at");                                    // decode it as usual
    emitter.instruction("push rbp");                                            // save the caller frame pointer
    emitter.instruction("mov rbp, rsp");                                        // establish the frame
    emitter.instruction("sub rsp, 64");                                         // arguments, destination, index and cell
    emitter.instruction("mov QWORD PTR [rbp - 8], rdi");                        // keep the base
    emitter.instruction("mov QWORD PTR [rbp - 16], rsi");                       // keep the position
    emitter.instruction("mov QWORD PTR [rbp - 24], rdx");                       // keep the end
    emitter.instruction("mov QWORD PTR [rbp - 48], rcx");                       // keep the key this value is stored under
    emitter.instruction("mov QWORD PTR [rbp - 56], r8");                        // keep the key high word
    emitter.instruction("mov QWORD PTR [rbp - 64], r9");                        // keep the index of its container
    emitter.instruction("cmp r10d, 82");                                        // does the child name an earlier value?
    emitter.instruction("je __rt_unser_at_slot_ref");                           // share its cell when it has one

    // -- a new value: give it a cell when a later R: names it --
    abi::emit_load_symbol_to_reg(emitter, "r9", "_unser_count", 0);
    emitter.instruction("cmp r9, QWORD PTR [rip + _unser_cap]");                // is this value's index inside the registry?
    emitter.instruction("jae __rt_unser_at_slot_plain");                        // an unnumbered root or overflow value has no slot
    emitter.instruction("mov QWORD PTR [rbp - 32], r9");                        // keep the index
    // -- remember where this value lives, so an R: cannot name its own destination --
    abi::emit_symbol_address(emitter, "r10", "_unser_homes_ptr");
    emitter.instruction("mov r10, QWORD PTR [r10]");                            // current homes buffer
    emitter.instruction("shl r9, 5");                                           // home record offset of this index
    emitter.instruction("add r10, r9");                                         // address of the record
    emitter.instruction("mov r11, QWORD PTR [rbp - 8]");                        // input the container was read from
    emitter.instruction("mov QWORD PTR [r10], r11");                            // record the input
    emitter.instruction("mov r11, QWORD PTR [rbp - 64]");                       // container index
    emitter.instruction("mov QWORD PTR [r10 + 8], r11");                        // record the container
    emitter.instruction("mov r11, QWORD PTR [rbp - 48]");                       // key low word
    emitter.instruction("mov QWORD PTR [r10 + 16], r11");                       // record it
    emitter.instruction("mov r11, QWORD PTR [rbp - 56]");                       // key high word
    emitter.instruction("mov QWORD PTR [r10 + 24], r11");                       // record it
    emitter.instruction("call __rt_unser_cell_new");                            // allocate a cell that can take a property type
    emitter.instruction("mov QWORD PTR [rbp - 40], rax");                       // keep the cell
    emitter.instruction("call __rt_unserialize_defer_data");                    // the registry owns the first reference
    emitter.instruction("mov r9, QWORD PTR [rbp - 40]");                        // reload the cell
    abi::emit_store_reg_to_symbol(emitter, "r9", "_unser_ref_pending", 0);
    emitter.instruction("mov rdi, QWORD PTR [rbp - 8]");                        // reload the base
    emitter.instruction("mov rsi, QWORD PTR [rbp - 16]");                       // reload the position
    emitter.instruction("mov rdx, QWORD PTR [rbp - 24]");                       // reload the end
    emitter.instruction("call __rt_unser_at");                                  // decode the value, which publishes the cell
    emitter.instruction("test rax, rax");                                       // did the child parse?
    emitter.instruction("jz __rt_unser_at_slot_out");                           // a failed child fails the container
    emitter.instruction("mov QWORD PTR [rbp - 16], rdx");                       // keep the new position
    emitter.instruction("mov r9, QWORD PTR [rbp - 40]");                        // reload the cell
    emitter.instruction("cmp QWORD PTR [r9], 0");                               // did an object publish itself into the cell?
    emitter.instruction("jne __rt_unser_at_slot_held");                         // then the cell already holds its value
    emitter.instruction("mov QWORD PTR [r9], rax");                             // the cell takes ownership of the value
    emitter.instruction("jmp __rt_unser_at_slot_register");                     // publish the cell
    emitter.label("__rt_unser_at_slot_held");
    emitter.instruction("call __rt_decref_mixed");                              // drop the decoder's reference to the object box
    emitter.instruction("mov r9, QWORD PTR [rbp - 40]");                        // reload the cell
    emitter.label("__rt_unser_at_slot_register");
    emitter.instruction("mov r10, QWORD PTR [rbp - 32]");                       // reload the index
    abi::emit_symbol_address(emitter, "r11", "_unser_values_ptr");
    emitter.instruction("mov r11, QWORD PTR [r11]");                            // current values buffer
    emitter.instruction("mov QWORD PTR [r11 + r10 * 8], r9");                   // later references resolve to the cell
    emitter.instruction("mov rax, r9");                                         // the container takes its own reference
    emitter.instruction("call __rt_incref");                                    // count the container's owner
    emitter.instruction("mov rax, QWORD PTR [rbp - 40]");                       // return the cell
    emitter.instruction("mov rdx, QWORD PTR [rbp - 16]");                       // and the new position
    emitter.instruction("jmp __rt_unser_at_slot_out");                          // done

    // -- R:N; share the cell of value N when it has one --
    emitter.label("__rt_unser_at_slot_ref");
    emitter.instruction("lea r10, [rdi + rsi + 2]");                            // skip the marker and colon
    emitter.instruction("xor r11, r11");                                        // index accumulator
    emitter.label("__rt_unser_at_slot_digit");
    emitter.instruction("movzx r9d, BYTE PTR [r10]");                           // next byte
    emitter.instruction("sub r9d, 48");                                         // digit value
    emitter.instruction("cmp r9d, 9");                                          // is it still a digit?
    emitter.instruction("ja __rt_unser_at_slot_index");                         // the semicolon ends the index
    emitter.instruction("imul r11, r11, 10");                                   // shift the accumulator
    emitter.instruction("add r11, r9");                                         // add the digit
    emitter.instruction("add r10, 1");                                          // advance
    emitter.instruction("jmp __rt_unser_at_slot_digit");                        // continue
    emitter.label("__rt_unser_at_slot_index");
    emitter.instruction("test r11, r11");                                       // index 0 is the decoder's failure
    emitter.instruction("jz __rt_unser_at_slot_plain");                         // let it reject the input
    abi::emit_load_symbol_to_reg(emitter, "r9", "_unser_count", 0);
    emitter.instruction("cmp r11, r9");                                         // does the index name a parsed value?
    emitter.instruction("jg __rt_unser_at_slot_plain");                         // let the decoder reject it
    emitter.instruction("sub r11, 1");                                          // zero-based slot
    emitter.instruction("cmp r11, QWORD PTR [rip + _unser_cap]");               // is it inside the registry?
    emitter.instruction("jae __rt_unser_at_slot_plain");                        // no slot to share
    abi::emit_symbol_address(emitter, "r9", "_unser_values_ptr");
    emitter.instruction("mov r9, QWORD PTR [r9]");                              // current values buffer
    emitter.instruction("mov rax, QWORD PTR [r9 + r11 * 8]");                   // the registered box or cell
    emitter.instruction("cmp rax, 1");                                          // is anything published?
    emitter.instruction("jbe __rt_unser_at_slot_plain");                        // no: the decoder handles it
    emitter.instruction("mov QWORD PTR [rbp - 32], r10");                       // keep the semicolon address
    emitter.instruction("mov QWORD PTR [rbp - 40], r11");                       // keep the named slot
    emitter.instruction("mov rsi, r11");                                        // the named index
    emitter.instruction("call __rt_unser_resolve");                             // read its place
    emitter.instruction("mov r10, QWORD PTR [rbp - 32]");                       // reload the semicolon address
    emitter.instruction("mov r11, QWORD PTR [rbp - 40]");                       // reload the named slot
    emitter.instruction("cmp BYTE PTR [rax - 8], 8");                           // only a reference cell can be shared
    emitter.instruction("jne __rt_unser_at_slot_plain");                        // otherwise the decoder copies it

    // -- PHP rejects an R: naming the very place it is being stored in (a repeated key) --
    emitter.instruction("shl r11, 5");                                          // home record offset of the named value
    abi::emit_symbol_address(emitter, "r9", "_unser_homes_ptr");
    emitter.instruction("mov r9, QWORD PTR [r9]");                              // current homes buffer
    emitter.instruction("add r9, r11");                                         // address of the record
    emitter.instruction("mov r8, QWORD PTR [rbp - 8]");                         // current input
    emitter.instruction("cmp QWORD PTR [r9], r8");                              // same input?
    emitter.instruction("jne __rt_unser_at_slot_share");                        // no: a different place
    emitter.instruction("mov r8, QWORD PTR [rbp - 64]");                        // current container
    emitter.instruction("cmp QWORD PTR [r9 + 8], r8");                          // same container?
    emitter.instruction("jne __rt_unser_at_slot_share");                        // no: a different place
    emitter.instruction("mov QWORD PTR [rbp - 40], rax");                       // keep the cell across the key comparison
    emitter.instruction("mov QWORD PTR [rbp - 32], r10");                       // keep the semicolon address
    emitter.instruction("mov rdi, QWORD PTR [r9 + 16]");                        // key of the named value
    emitter.instruction("mov rsi, QWORD PTR [r9 + 24]");                        // its high word
    emitter.instruction("mov rdx, QWORD PTR [rbp - 48]");                       // key being stored
    emitter.instruction("mov rcx, QWORD PTR [rbp - 56]");                       // its high word
    emitter.instruction("call __rt_hash_key_eq");                               // same key?
    emitter.instruction("test rax, rax");                                       // does the value name itself?
    emitter.instruction("jnz __rt_unser_at_slot_self");                         // a value cannot reference itself
    emitter.instruction("mov rax, QWORD PTR [rbp - 40]");                       // reload the cell
    emitter.instruction("mov r10, QWORD PTR [rbp - 32]");                       // reload the semicolon address
    emitter.label("__rt_unser_at_slot_share");
    emitter.instruction("mov QWORD PTR [rbp - 40], rax");                       // keep the cell
    emitter.instruction("sub r10, QWORD PTR [rbp - 8]");                        // offset of the semicolon
    emitter.instruction("add r10, 1");                                          // step past it
    emitter.instruction("mov QWORD PTR [rbp - 16], r10");                       // keep the new position
    emitter.instruction("call __rt_incref");                                    // the container takes its own reference
    emitter.instruction("mov rax, QWORD PTR [rbp - 40]");                       // return the cell
    emitter.instruction("mov rdx, QWORD PTR [rbp - 16]");                       // and the new position
    emitter.label("__rt_unser_at_slot_out");
    emitter.instruction("leave");                                               // release the frame
    emitter.instruction("ret");                                                 // return rax=box or cell, rdx=newpos
    emitter.label("__rt_unser_at_slot_self");
    emitter.instruction("xor eax, eax");                                        // fail like PHP
    emitter.instruction("jmp __rt_unser_at_slot_out");                          // release the frame
    emitter.label("__rt_unser_at_slot_plain");
    emitter.instruction("mov rdi, QWORD PTR [rbp - 8]");                        // reload the base
    emitter.instruction("mov rsi, QWORD PTR [rbp - 16]");                       // reload the position
    emitter.instruction("mov rdx, QWORD PTR [rbp - 24]");                       // reload the end
    emitter.instruction("leave");                                               // release the frame
    emitter.instruction("jmp __rt_unser_at");                                   // tail-call the ordinary decoder
}

/// Emits the AArch64 publication of an object box that is about to decode its properties.
///
/// Input: x0=box, x9=registry index (in bounds). A cell waiting on that slot keeps it and
/// takes a reference to the box, so an `R:` inside the object shares the cell.
fn emit_publish_object_aarch64(emitter: &mut Emitter) {
    emitter.blank();
    emitter.comment("--- runtime: unserialize publishes an object ---");
    emitter.label_global("__rt_unser_publish_object");
    abi::emit_symbol_address(emitter, "x10", "_unser_values_ptr");
    emitter.instruction("ldr x10, [x10]");                                      // current values buffer
    emitter.instruction("ldr x11, [x10, x9, lsl #3]");                          // what the slot holds now
    emitter.instruction("cmp x11, #1");                                         // only empty or marked?
    emitter.instruction("b.ls __rt_unser_publish_object_box");                  // then the box takes the slot
    emitter.instruction("ldrb w12, [x11, #-8]");                                // heap kind of the entry
    emitter.instruction("cmp w12, #8");                                         // is a reference cell waiting?
    emitter.instruction("b.ne __rt_unser_publish_object_box");                  // a stale entry is replaced
    emitter.instruction("str x0, [x11]");                                       // the cell holds the object from now on
    emitter.instruction("b __rt_incref");                                       // with a reference of its own
    emitter.label("__rt_unser_publish_object_box");
    emitter.instruction("str x0, [x10, x9, lsl #3]");                           // publish before parsing so r: can resolve self-references
    emitter.instruction("ret");                                                 // the slot is published
}

/// Emits the x86_64 publication of an object box: rax=box, r10=registry index (in bounds).
fn emit_publish_object_x86_64(emitter: &mut Emitter) {
    emitter.blank();
    emitter.comment("--- runtime: unserialize publishes an object ---");
    emitter.label_global("__rt_unser_publish_object");
    abi::emit_symbol_address(emitter, "r11", "_unser_values_ptr");
    emitter.instruction("mov r11, QWORD PTR [r11]");                            // current values buffer
    emitter.instruction("mov r9, QWORD PTR [r11 + r10 * 8]");                   // what the slot holds now
    emitter.instruction("cmp r9, 1");                                           // only empty or marked?
    emitter.instruction("jbe __rt_unser_publish_object_box");                   // then the box takes the slot
    emitter.instruction("cmp BYTE PTR [r9 - 8], 8");                            // is a reference cell waiting?
    emitter.instruction("jne __rt_unser_publish_object_box");                   // a stale entry is replaced
    emitter.instruction("mov QWORD PTR [r9], rax");                             // the cell holds the object from now on
    emitter.instruction("jmp __rt_incref");                                     // with a reference of its own
    emitter.label("__rt_unser_publish_object_box");
    emitter.instruction("mov QWORD PTR [r11 + r10 * 8], rax");                  // publish before parsing so r: can resolve self-references
    emitter.instruction("ret");                                                 // the slot is published
}

/// Emits the AArch64 adapter between a reference cell and one declared property row.
///
/// Input: x0=object, x3=value box or cell, x14=property row. Preserves x0-x2, x9, x13
/// and x14. Returns x3=box to store, or 0 when the property was bound to the cell.
fn emit_prop_cell_aarch64(emitter: &mut Emitter) {
    emitter.blank();
    emitter.comment("--- runtime: unserialize property reference ---");
    emitter.label_global("__rt_unser_prop_cell");
    emitter.instruction("sub sp, sp, #96");                                     // preserved registers, values and frame record
    emitter.instruction("stp x29, x30, [sp, #80]");                             // save the frame pointer and return address
    emitter.instruction("add x29, sp, #80");                                    // establish the frame
    emitter.instruction("stp x0, x1, [sp]");                                    // preserve the object and key
    emitter.instruction("stp x2, x9, [sp, #16]");                               // preserve the key length and class id
    emitter.instruction("stp x13, x14, [sp, #32]");                             // preserve the row index and pointer
    emitter.instruction("str x3, [sp, #48]");                                   // keep the incoming value
    emitter.instruction("ldr x10, [x14, #24]");                                 // row value tag and storage flags
    emitter.instruction(&format!("tst x10, #{SERPROP_REFERENCE_PROPERTY_FLAG}")); // can this slot hold a reference?
    emitter.instruction("b.eq __rt_unser_prop_cell_inline");                    // inline storage never binds
    emitter.instruction(&format!("tst x10, #{SERPROP_MIXED_REFERENCE_PROPERTY_FLAG}")); // is it an unconstrained Mixed slot?
    emitter.instruction("b.ne __rt_unser_prop_cell_slot");                      // anything may be shared with it
    emitter.instruction("and x10, x10, #255");                                  // value tag of the slot
    emitter.instruction("cmp x10, #7");                                         // does it hold a boxed value?
    emitter.instruction("b.ne __rt_unser_prop_cell_inline");                    // raw cells never bind
    emitter.instruction("ldr x11, [x14, #16]");                                 // property byte offset
    emitter.instruction("ldr x11, [x0, x11]");                                  // cell the slot holds now
    emitter.instruction("cbz x11, __rt_unser_prop_cell_inline");                // no cell to carry its type
    emitter.instruction("ldr x11, [x11, #-8]");                                 // cell header
    emitter.instruction(&format!("tst x11, #{PROPERTY_REFERENCE_CELL_FLAG}"));  // does the cell record the declared type?
    emitter.instruction("b.eq __rt_unser_prop_cell_inline");                    // an unrecorded typed slot takes a checked copy
    emitter.label("__rt_unser_prop_cell_slot");
    emitter.instruction("ldr x11, [x14, #16]");                                 // property byte offset
    emitter.instruction("add x11, x0, x11");                                    // address of the slot
    emitter.instruction("str x11, [sp, #56]");                                  // keep it
    emitter.instruction("ldr x12, [x11]");                                      // cell the slot holds now
    emitter.instruction("str x12, [sp, #64]");                                  // keep it
    emitter.instruction("ldrb w10, [x3, #-8]");                                 // heap kind of the incoming value
    emitter.instruction("cmp w10, #8");                                         // is it a reference cell?
    emitter.instruction("b.eq __rt_unser_prop_cell_bind");                      // bind the property to it

    // -- a repeated name replaces a shared binding instead of writing through it --
    emitter.instruction("cbz x12, __rt_unser_prop_cell_keep");                  // no cell to detach
    emitter.instruction("ldr w10, [x12, #-12]");                                // owners of the current cell
    emitter.instruction("cmp w10, #1");                                         // is it shared?
    emitter.instruction("b.ls __rt_unser_prop_cell_keep");                      // a private cell takes the value as usual
    emitter.instruction("bl __rt_unser_cell_new");                              // allocate a cell that can take a property type
    emitter.instruction("ldr x3, [sp, #48]");                                   // reload the parsed box
    emitter.instruction("str x3, [x0]");                                        // move it into the cell
    emitter.instruction("str x0, [sp, #48]");                                   // the cell is now the incoming value
    emitter.instruction("bl __rt_incref");                                      // the registry keeps its own reference to the cell
    emitter.instruction("ldr x0, [sp, #48]");                                   // reload the cell
    emitter.instruction("bl __rt_unserialize_defer_data");                      // released when decoding ends

    emitter.label("__rt_unser_prop_cell_bind");
    emitter.instruction("ldr x0, [sp, #64]");                                   // cell being replaced
    emitter.instruction("cbz x0, __rt_unser_prop_cell_store");                  // nothing to retire
    emitter.instruction("ldr x1, [sp]");                                        // the object holding the property
    emitter.instruction("ldr x2, [sp, #48]");                                   // the new cell
    emitter.instruction("ldr x3, [sp]");                                        // the same object takes the source
    emitter.instruction("ldr x4, [sp, #56]");                                   // address of the slot
    emitter.instruction("sub x4, x4, x1");                                      // as an offset into the object
    emitter.instruction("bl __rt_reference_source_transfer");                   // record the property as a source of the new cell
    emitter.instruction("ldr x0, [sp, #48]");                                   // the new cell
    emitter.instruction("bl __rt_unser_note_rebind");                           // later R: naming this property reads it
    emitter.label("__rt_unser_prop_cell_release");
    emitter.instruction("ldr x0, [sp, #64]");                                   // cell being replaced
    emitter.instruction("bl __rt_decref_any");                                  // release the property's share
    emitter.label("__rt_unser_prop_cell_store");
    emitter.instruction("ldr x11, [sp, #56]");                                  // address of the slot
    emitter.instruction("ldr x3, [sp, #48]");                                   // the new cell
    emitter.instruction("str x3, [x11]");                                       // bind the property to it
    emitter.instruction("mov x3, #0");                                          // nothing is left to store
    emitter.instruction("b __rt_unser_prop_cell_done");                         // restore and return

    emitter.label("__rt_unser_prop_cell_keep");
    emitter.instruction("ldr x3, [sp, #48]");                                   // store the parsed box as usual
    emitter.instruction("b __rt_unser_prop_cell_done");                         // restore and return

    emitter.label("__rt_unser_prop_cell_inline");
    emitter.instruction("ldr x3, [sp, #48]");                                   // incoming value
    emitter.instruction("ldrb w10, [x3, #-8]");                                 // heap kind of the incoming value
    emitter.instruction("cmp w10, #8");                                         // is it a reference cell?
    emitter.instruction("b.ne __rt_unser_prop_cell_done");                      // ordinary boxes are stored as they are
    emitter.instruction("ldr x0, [x3]");                                        // value the cell holds
    emitter.instruction("bl __rt_mixed_clone");                                 // copy it for this property
    emitter.instruction("ldr x9, [sp, #48]");                                   // reload the cell
    emitter.instruction("str x0, [sp, #48]");                                   // keep the copy
    emitter.instruction("mov x0, x9");                                          // release this property's cell reference
    emitter.instruction("bl __rt_decref_any");                                  // the registry still owns the cell
    emitter.instruction("ldr x3, [sp, #48]");                                   // store the copy
    emitter.label("__rt_unser_prop_cell_done");
    emitter.instruction("ldp x0, x1, [sp]");                                    // restore the object and key
    emitter.instruction("ldp x2, x9, [sp, #16]");                               // restore the key length and class id
    emitter.instruction("ldp x13, x14, [sp, #32]");                             // restore the row index and pointer
    emitter.instruction("ldp x29, x30, [sp, #80]");                             // restore the frame pointer and return address
    emitter.instruction("add sp, sp, #96");                                     // release the frame
    emitter.instruction("ret");                                                 // return x3
}

/// Emits the x86_64 adapter between a reference cell and one declared property row.
///
/// Input: rdi=object, rsi=value box or cell, rdx=property row. Returns rax=box to store,
/// or 0 when the property was bound to the cell.
fn emit_prop_cell_x86_64(emitter: &mut Emitter) {
    emitter.blank();
    emitter.comment("--- runtime: unserialize property reference ---");
    emitter.label_global("__rt_unser_prop_cell");
    emitter.instruction("push rbp");                                            // save the caller frame pointer
    emitter.instruction("mov rbp, rsp");                                        // establish the frame
    emitter.instruction("sub rsp, 32");                                         // value, slot and old-cell spills
    emitter.instruction("mov QWORD PTR [rbp - 8], rsi");                        // keep the incoming value
    emitter.instruction("mov QWORD PTR [rbp - 32], rdi");                       // keep the object
    emitter.instruction("mov rax, QWORD PTR [rdx + 24]");                       // row value tag and storage flags
    emitter.instruction(&format!("test rax, {SERPROP_REFERENCE_PROPERTY_FLAG}")); // can this slot hold a reference?
    emitter.instruction("jz __rt_unser_prop_cell_inline");                      // inline storage never binds
    emitter.instruction(&format!("test rax, {SERPROP_MIXED_REFERENCE_PROPERTY_FLAG}")); // is it an unconstrained Mixed slot?
    emitter.instruction("jnz __rt_unser_prop_cell_slot");                       // anything may be shared with it
    emitter.instruction("and rax, 255");                                        // value tag of the slot
    emitter.instruction("cmp rax, 7");                                          // does it hold a boxed value?
    emitter.instruction("jne __rt_unser_prop_cell_inline");                     // raw cells never bind
    emitter.instruction("mov r8, QWORD PTR [rdx + 16]");                        // property byte offset
    emitter.instruction("mov r8, QWORD PTR [rdi + r8]");                        // cell the slot holds now
    emitter.instruction("test r8, r8");                                         // is there a cell to carry its type?
    emitter.instruction("jz __rt_unser_prop_cell_inline");                      // no
    emitter.instruction(&format!("test QWORD PTR [r8 - 8], {PROPERTY_REFERENCE_CELL_FLAG}")); // does the cell record the declared type?
    emitter.instruction("jz __rt_unser_prop_cell_inline");                      // an unrecorded typed slot takes a checked copy
    emitter.label("__rt_unser_prop_cell_slot");
    emitter.instruction("mov r8, QWORD PTR [rdx + 16]");                        // property byte offset
    emitter.instruction("lea r8, [rdi + r8]");                                  // address of the slot
    emitter.instruction("mov QWORD PTR [rbp - 16], r8");                        // keep it
    emitter.instruction("mov r9, QWORD PTR [r8]");                              // cell the slot holds now
    emitter.instruction("mov QWORD PTR [rbp - 24], r9");                        // keep it
    emitter.instruction("cmp BYTE PTR [rsi - 8], 8");                           // is the incoming value a reference cell?
    emitter.instruction("je __rt_unser_prop_cell_bind");                        // bind the property to it

    // -- a repeated name replaces a shared binding instead of writing through it --
    emitter.instruction("test r9, r9");                                         // is there a cell to detach?
    emitter.instruction("jz __rt_unser_prop_cell_keep");                        // no
    emitter.instruction("cmp DWORD PTR [r9 - 12], 1");                          // is it shared?
    emitter.instruction("jbe __rt_unser_prop_cell_keep");                       // a private cell takes the value as usual
    emitter.instruction("call __rt_unser_cell_new");                            // allocate a cell that can take a property type
    emitter.instruction("mov r8, QWORD PTR [rbp - 8]");                         // reload the parsed box
    emitter.instruction("mov QWORD PTR [rax], r8");                             // move it into the cell
    emitter.instruction("mov QWORD PTR [rbp - 8], rax");                        // the cell is now the incoming value
    emitter.instruction("call __rt_incref");                                    // the registry keeps its own reference to the cell
    emitter.instruction("mov rax, QWORD PTR [rbp - 8]");                        // reload the cell
    emitter.instruction("call __rt_unserialize_defer_data");                    // released when decoding ends

    emitter.label("__rt_unser_prop_cell_bind");
    emitter.instruction("mov rdi, QWORD PTR [rbp - 24]");                       // cell being replaced
    emitter.instruction("test rdi, rdi");                                       // is there one to retire?
    emitter.instruction("jz __rt_unser_prop_cell_store");                       // no
    emitter.instruction("mov rsi, QWORD PTR [rbp - 32]");                       // the object holding the property
    emitter.instruction("mov rdx, QWORD PTR [rbp - 8]");                        // the new cell
    emitter.instruction("mov rcx, rsi");                                        // the same object takes the source
    emitter.instruction("mov r8, QWORD PTR [rbp - 16]");                        // address of the slot
    emitter.instruction("sub r8, rsi");                                         // as an offset into the object
    emitter.instruction("call __rt_reference_source_transfer");                 // record the property as a source of the new cell
    emitter.instruction("mov rax, QWORD PTR [rbp - 8]");                        // the new cell
    emitter.instruction("call __rt_unser_note_rebind");                         // later R: naming this property reads it
    emitter.label("__rt_unser_prop_cell_release");
    emitter.instruction("mov rax, QWORD PTR [rbp - 24]");                       // cell being replaced
    emitter.instruction("call __rt_decref_any");                                // release the property's share
    emitter.label("__rt_unser_prop_cell_store");
    emitter.instruction("mov r8, QWORD PTR [rbp - 16]");                        // address of the slot
    emitter.instruction("mov rax, QWORD PTR [rbp - 8]");                        // the new cell
    emitter.instruction("mov QWORD PTR [r8], rax");                             // bind the property to it
    emitter.instruction("xor eax, eax");                                        // nothing is left to store
    emitter.instruction("leave");                                               // release the frame
    emitter.instruction("ret");                                                 // report the bound property

    emitter.label("__rt_unser_prop_cell_keep");
    emitter.instruction("mov rax, QWORD PTR [rbp - 8]");                        // store the parsed box as usual
    emitter.instruction("leave");                                               // release the frame
    emitter.instruction("ret");                                                 // return the box

    emitter.label("__rt_unser_prop_cell_inline");
    emitter.instruction("mov rax, QWORD PTR [rbp - 8]");                        // incoming value
    emitter.instruction("cmp BYTE PTR [rax - 8], 8");                           // is it a reference cell?
    emitter.instruction("jne __rt_unser_prop_cell_ret");                        // store ordinary boxes as they are
    emitter.instruction("mov rax, QWORD PTR [rax]");                            // value the cell holds
    emitter.instruction("call __rt_mixed_clone");                               // copy it for this property
    emitter.instruction("mov QWORD PTR [rbp - 16], rax");                       // keep the copy
    emitter.instruction("mov rax, QWORD PTR [rbp - 8]");                        // release this property's cell reference
    emitter.instruction("call __rt_decref_any");                                // the registry still owns the cell
    emitter.instruction("mov rax, QWORD PTR [rbp - 16]");                       // store the copy
    emitter.label("__rt_unser_prop_cell_ret");
    emitter.instruction("leave");                                               // release the frame
    emitter.instruction("ret");                                                 // return the box to store
}
