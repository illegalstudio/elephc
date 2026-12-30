//! Purpose:
//! Emits the `__rt_hex2bin`, `__rt_hex2bin_loop` runtime helper assembly for hex2bin.
//! Keeps PHP byte-string pointer/length behavior and target-specific ABI variants in one focused emitter.
//!
//! Called from:
//! - `crate::runtime::emitters::emit_runtime()` via `crate::runtime::strings`.
//!
//! Key details:
//! - String helpers use PHP pointer/length pairs and target ABI return registers; heap-backed results must remain refcount-compatible.

use crate::{emit::Emitter, platform::Arch};

/// Emits the `__rt_hex2bin` runtime helper for converting a hex string to binary.
/// Dispatches to the target-specific implementation (x86_64 Linux calls
/// `emit_hex2bin_linux_x86_64`; other targets use the inline ARM64 fallback).
/// Input: x1=hex string pointer, x2=hex string length. Output: x1/x2=result (pointer/length).
/// The decoded bytes are appended to the shared concat buffer; the concat buffer offset is updated atomically.
pub fn emit_hex2bin(emitter: &mut Emitter) {
    if emitter.target.arch == Arch::X86_64 {
        emit_hex2bin_linux_x86_64(emitter);
        return;
    }

    emitter.blank();
    emitter.comment("--- runtime: hex2bin ---");
    emitter.label_global("__rt_hex2bin");

    // -- reserve the decoded result before writing anything (1 byte out per 2 in, so len is an upper bound) --
    emitter.instruction("sub sp, sp, #32");                                     // allocate spill space for the borrowed hexadecimal string
    emitter.instruction("stp x29, x30, [sp, #16]");                             // save frame pointer and return address across the reservation call
    emitter.instruction("add x29, sp, #16");                                    // establish the hex2bin helper frame pointer
    emitter.instruction("stp x1, x2, [sp]");                                    // save the hexadecimal pointer and length across the reservation call
    emitter.instruction("mov x0, x2");                                          // the decoded payload never exceeds the hexadecimal character count
    emitter.instruction("bl __rt_concat_reserve");                              // reserve scratch or heap storage for the decoded result
    emitter.instruction("mov x9, x0");                                          // destination pointer
    emitter.instruction("mov x10, x0");                                         // save result start
    emitter.instruction("ldp x1, x2, [sp]");                                    // reload the borrowed hexadecimal pointer and length
    emitter.instruction("mov x11, x2");                                         // remaining hex chars

    emitter.label("__rt_hex2bin_loop");
    emitter.instruction("cmp x11, #2");                                         // need at least 2 hex chars
    emitter.instruction("b.lt __rt_hex2bin_done");                              // not enough → done

    // -- parse high nibble (inline hex digit conversion) --
    emitter.instruction("ldrb w12, [x1], #1");                                  // load first hex char
    emitter.instruction("cmp w12, #57");                                        // <= '9'?
    emitter.instruction("b.le 1f");                                             // yes → numeric
    emitter.instruction("cmp w12, #70");                                        // <= 'F'?
    emitter.instruction("b.le 2f");                                             // yes → uppercase
    emitter.instruction("sub w12, w12, #87");                                   // 'a'-'f' → 10-15
    emitter.instruction("b 3f");                                                // done with high nibble
    emitter.raw("1:");
    emitter.instruction("sub w12, w12, #48");                                   // '0'-'9' → 0-9
    emitter.instruction("b 3f");                                                // done
    emitter.raw("2:");
    emitter.instruction("sub w12, w12, #55");                                   // 'A'-'F' → 10-15
    emitter.raw("3:");
    emitter.instruction("lsl w13, w12, #4");                                    // shift to high nibble

    // -- parse low nibble (inline hex digit conversion) --
    emitter.instruction("ldrb w12, [x1], #1");                                  // load second hex char
    emitter.instruction("cmp w12, #57");                                        // <= '9'?
    emitter.instruction("b.le 4f");                                             // yes → numeric
    emitter.instruction("cmp w12, #70");                                        // <= 'F'?
    emitter.instruction("b.le 5f");                                             // yes → uppercase
    emitter.instruction("sub w12, w12, #87");                                   // 'a'-'f' → 10-15
    emitter.instruction("b 6f");                                                // done with low nibble
    emitter.raw("4:");
    emitter.instruction("sub w12, w12, #48");                                   // '0'-'9' → 0-9
    emitter.instruction("b 6f");                                                // done
    emitter.raw("5:");
    emitter.instruction("sub w12, w12, #55");                                   // 'A'-'F' → 10-15
    emitter.raw("6:");
    emitter.instruction("orr w13, w13, w12");                                   // combine high and low nibbles
    emitter.instruction("strb w13, [x9], #1");                                  // store decoded byte
    emitter.instruction("sub x11, x11, #2");                                    // consumed 2 hex chars
    emitter.instruction("b __rt_hex2bin_loop");                                 // next pair

    emitter.label("__rt_hex2bin_done");
    emitter.instruction("mov x1, x10");                                         // result pointer
    emitter.instruction("sub x2, x9, x10");                                     // result length
    emitter.instruction("bl __rt_concat_publish");                              // advance the concat scratch offset only for scratch-backed results
    emitter.instruction("ldp x29, x30, [sp, #16]");                             // restore frame pointer and return address
    emitter.instruction("add sp, sp, #32");                                     // release the hex2bin helper frame
    emitter.instruction("ret");                                                 // return
}

/// Emits the x86_64 Linux variant of `__rt_hex2bin`. Uses the System V AMD64 ABI:
/// input: rax=hex string pointer, rdx=hex string length; output: rax/rdx=result (pointer/length).
/// Appends decoded bytes to the shared concat buffer and updates `_concat_off`.
fn emit_hex2bin_linux_x86_64(emitter: &mut Emitter) {
    emitter.blank();
    emitter.comment("--- runtime: hex2bin ---");
    emitter.label_global("__rt_hex2bin");

    emitter.instruction("push rbp");                                            // preserve the caller frame pointer across the reservation and publish calls
    emitter.instruction("mov rbp, rsp");                                        // establish a stable frame base for the borrowed hexadecimal string
    emitter.instruction("sub rsp, 32");                                         // reserve aligned spill slots for the hexadecimal pointer and length
    emitter.instruction("mov QWORD PTR [rbp - 8], rax");                        // save the hexadecimal source pointer across the reservation call
    emitter.instruction("mov QWORD PTR [rbp - 16], rdx");                       // save the hexadecimal character count across the reservation call
    emitter.instruction("mov rax, rdx");                                        // the decoded payload never exceeds the hexadecimal character count
    emitter.instruction("call __rt_concat_reserve");                            // reserve scratch or heap storage for the decoded result
    emitter.instruction("mov r9, rax");                                         // compute the destination pointer at the reserved result start
    emitter.instruction("mov r10, r9");                                         // preserve the decoded string start pointer for the return value
    emitter.instruction("mov rcx, QWORD PTR [rbp - 16]");                       // copy the hexadecimal character count into a decrementing loop counter
    emitter.instruction("mov rsi, QWORD PTR [rbp - 8]");                        // copy the hexadecimal source pointer into a cursor register for byte-by-byte reads

    emitter.label("__rt_hex2bin_loop_linux_x86_64");
    emitter.instruction("cmp rcx, 2");                                          // check whether at least one complete hexadecimal pair remains
    emitter.instruction("jl __rt_hex2bin_done_linux_x86_64");                   // stop once fewer than two hexadecimal characters remain

    emitter.instruction("movzx eax, BYTE PTR [rsi]");                           // load the high-nibble hexadecimal character and widen it for conversion
    emitter.instruction("add rsi, 1");                                          // advance the source cursor past the high-nibble character
    emitter.instruction("cmp eax, 57");                                         // decide whether the high nibble is numeric or alphabetic
    emitter.instruction("jle __rt_hex2bin_hi_num_linux_x86_64");                // branch when the high nibble is in the '0'-'9' range
    emitter.instruction("cmp eax, 70");                                         // decide whether the high nibble is uppercase hexadecimal
    emitter.instruction("jle __rt_hex2bin_hi_upper_linux_x86_64");              // branch when the high nibble is in the 'A'-'F' range
    emitter.instruction("sub eax, 87");                                         // map lowercase 'a'-'f' to nibble values 10-15
    emitter.instruction("jmp __rt_hex2bin_hi_done_linux_x86_64");               // skip the alternate conversion branches after handling lowercase input
    emitter.label("__rt_hex2bin_hi_num_linux_x86_64");
    emitter.instruction("sub eax, 48");                                         // map numeric '0'-'9' to nibble values 0-9
    emitter.instruction("jmp __rt_hex2bin_hi_done_linux_x86_64");               // skip the uppercase conversion branch after handling numeric input
    emitter.label("__rt_hex2bin_hi_upper_linux_x86_64");
    emitter.instruction("sub eax, 55");                                         // map uppercase 'A'-'F' to nibble values 10-15
    emitter.label("__rt_hex2bin_hi_done_linux_x86_64");
    emitter.instruction("mov edx, eax");                                        // preserve the converted high nibble before parsing the low nibble
    emitter.instruction("shl edx, 4");                                          // move the converted high nibble into the upper half of the decoded output byte

    emitter.instruction("movzx eax, BYTE PTR [rsi]");                           // load the low-nibble hexadecimal character and widen it for conversion
    emitter.instruction("add rsi, 1");                                          // advance the source cursor past the low-nibble character
    emitter.instruction("cmp eax, 57");                                         // decide whether the low nibble is numeric or alphabetic
    emitter.instruction("jle __rt_hex2bin_lo_num_linux_x86_64");                // branch when the low nibble is in the '0'-'9' range
    emitter.instruction("cmp eax, 70");                                         // decide whether the low nibble is uppercase hexadecimal
    emitter.instruction("jle __rt_hex2bin_lo_upper_linux_x86_64");              // branch when the low nibble is in the 'A'-'F' range
    emitter.instruction("sub eax, 87");                                         // map lowercase 'a'-'f' to nibble values 10-15
    emitter.instruction("jmp __rt_hex2bin_lo_done_linux_x86_64");               // skip the alternate conversion branches after handling lowercase input
    emitter.label("__rt_hex2bin_lo_num_linux_x86_64");
    emitter.instruction("sub eax, 48");                                         // map numeric '0'-'9' to nibble values 0-9
    emitter.instruction("jmp __rt_hex2bin_lo_done_linux_x86_64");               // skip the uppercase conversion branch after handling numeric input
    emitter.label("__rt_hex2bin_lo_upper_linux_x86_64");
    emitter.instruction("sub eax, 55");                                         // map uppercase 'A'-'F' to nibble values 10-15
    emitter.label("__rt_hex2bin_lo_done_linux_x86_64");
    emitter.instruction("or edx, eax");                                         // combine the high and low nibbles into the decoded output byte
    emitter.instruction("mov BYTE PTR [r9], dl");                               // write the decoded byte to the destination buffer
    emitter.instruction("add r9, 1");                                           // advance the destination cursor after writing one decoded byte
    emitter.instruction("sub rcx, 2");                                          // record that one hexadecimal character pair has been consumed
    emitter.instruction("jmp __rt_hex2bin_loop_linux_x86_64");                  // continue decoding subsequent hexadecimal character pairs

    emitter.label("__rt_hex2bin_done_linux_x86_64");
    emitter.instruction("mov rax, r10");                                        // return the decoded string start pointer in the standard x86_64 string result register
    emitter.instruction("mov rdx, r9");                                         // copy the destination cursor into the length scratch register
    emitter.instruction("sub rdx, r10");                                        // compute the decoded string length from the written byte count
    emitter.instruction("call __rt_concat_publish");                            // advance the concat scratch offset only for scratch-backed results
    emitter.instruction("add rsp, 32");                                         // release the hex2bin spill slots before returning the decoded string
    emitter.instruction("pop rbp");                                             // restore the caller frame pointer before returning the decoded string
    emitter.instruction("ret");                                                 // return the decoded string through the standard x86_64 string result registers
}
