//! Purpose:
//! Emits the `__rt_fputcsv` runtime helper: formats one PHP string array as a CSV record
//! with php-src's `php_fputcsv()` quoting rules and writes it with a single descriptor write.
//!
//! Called from:
//! - `crate::codegen_support::runtime::emitters::emit_runtime()` via `crate::codegen_support::runtime::io`.
//!
//! Key details:
//! - A field is enclosed when it contains the separator, the enclosure, the escape byte
//!   (unless the escape is empty), `\n`, `\r`, `\t`, or a space.
//! - Inside an enclosed field an enclosure byte is doubled unless the escape byte directly
//!   precedes it; the escape byte itself is written verbatim.
//! - The record (fields, separators, and the caller's `$eol`) is assembled in one heap block
//!   sized for the worst case, written through `__rt_fd_write` (wrapper-aware) in one call,
//!   and freed. The written byte count is returned.
//! - A real failure of the raw write (recorded by `__rt_fd_write`) returns -1 after
//!   publishing errno, the record's requested length, and the descriptor for
//!   `__rt_stream_write_notice`, so `fputcsv()` reports PHP's notice and `false`.
//!   Otherwise the published errno is cleared, so a negative user-wrapper total still
//!   becomes `false` but never reuses an earlier `fwrite()` failure's notice.

use crate::codegen_support::{abi, emit::Emitter, platform::Arch};

use super::fd_write::{FD_WRITE_ERRNO_SYMBOL, FD_WRITE_LEN_SYMBOL};
use super::fwrite::{WRITE_ERRNO_SYMBOL, WRITE_FD_SYMBOL, WRITE_LEN_SYMBOL};

/// Emits `__rt_fputcsv` for the current target.
///
/// AArch64 input: `x0` = fd, `x1` = string array, `x2` = packed controls, `x3`/`x4` = `$eol`.
/// x86_64 input: `rdi` = fd, `rsi` = string array, `rdx` = packed controls, `rcx`/`r8` = `$eol`.
/// Output: `x0` / `rax` = bytes written by `__rt_fd_write`, or -1 after a failed raw write.
pub fn emit_fputcsv(emitter: &mut Emitter) {
    if emitter.target.arch == Arch::X86_64 {
        emit_fputcsv_linux_x86_64(emitter);
        return;
    }

    // Register plan (callee-saved): x19 = fd, x20 = array, x21 = controls, x22/x23 = eol,
    // x24 = record base, x25 = record cursor, x26 = field index, x27 = field count.
    emitter.blank();
    emitter.comment("--- runtime: fputcsv ---");
    emitter.label_global("__rt_fputcsv");
    emitter.instruction("sub sp, sp, #96");                                     // reserve callee-saved spills and frame linkage
    emitter.instruction("stp x29, x30, [sp, #80]");                             // save frame pointer and return address
    emitter.instruction("add x29, sp, #80");                                    // establish the fputcsv frame
    emitter.instruction("stp x19, x20, [sp, #0]");                              // preserve callee-saved x19/x20
    emitter.instruction("stp x21, x22, [sp, #16]");                             // preserve callee-saved x21/x22
    emitter.instruction("stp x23, x24, [sp, #32]");                             // preserve callee-saved x23/x24
    emitter.instruction("stp x25, x26, [sp, #48]");                             // preserve callee-saved x25/x26
    emitter.instruction("str x27, [sp, #64]");                                  // preserve callee-saved x27
    emitter.instruction("mov x19, x0");                                         // keep the stream fd
    emitter.instruction("mov x20, x1");                                         // keep the fields array
    emitter.instruction("mov x21, x2");                                         // keep the packed controls
    emitter.instruction("mov x22, x3");                                         // keep the eol pointer
    emitter.instruction("mov x23, x4");                                         // keep the eol length
    emitter.instruction("ldr x27, [x20]");                                      // field count from the array header
    abi::emit_store_zero_to_symbol(emitter, FD_WRITE_ERRNO_SYMBOL, 0);
    abi::emit_store_zero_to_symbol(emitter, FD_WRITE_LEN_SYMBOL, 0);

    // -- worst case: every field doubled plus two enclosures and a separator --
    emitter.instruction("add x9, x23, #1");                                     // eol bytes plus one spare byte
    emitter.instruction("mov x10, #0");                                         // sizing index
    emitter.label("__rt_fputcsv_size");
    emitter.instruction("cmp x10, x27");                                        // sized every field?
    emitter.instruction("b.hs __rt_fputcsv_alloc");                             // allocate the record block
    emitter.instruction("lsl x11, x10, #4");                                    // string slots are 16 bytes
    emitter.instruction("add x11, x20, x11");                                   // slot address before the header skip
    emitter.instruction("ldr x12, [x11, #32]");                                 // field length
    emitter.instruction("add x9, x9, x12, lsl #1");                             // every byte may be doubled
    emitter.instruction("add x9, x9, #3");                                      // two enclosures and a separator
    emitter.instruction("add x10, x10, #1");                                    // next field
    emitter.instruction("b __rt_fputcsv_size");                                 // keep sizing
    emitter.label("__rt_fputcsv_alloc");
    emitter.instruction("mov x0, x9");                                          // worst-case record size
    emitter.instruction("bl __rt_heap_alloc");                                  // allocate the record block
    emitter.instruction("mov x24, x0");                                         // record base
    emitter.instruction("mov x25, x0");                                         // record cursor
    emitter.instruction("mov x26, #0");                                         // first field
    emitter.instruction("ubfx w14, w21, #8, #8");                               // enclosure byte
    emitter.instruction("lsr x15, x21, #16");                                   // escape byte (256 = none)
    emitter.instruction("and w16, w21, #0xff");                                 // separator byte

    // -- one field per iteration --
    emitter.label("__rt_fputcsv_loop");
    emitter.instruction("cmp x26, x27");                                        // formatted every field?
    emitter.instruction("b.hs __rt_fputcsv_eol");                               // append the line ending
    emitter.instruction("cbz x26, __rt_fputcsv_field");                         // no separator before the first field
    emitter.instruction("strb w16, [x25], #1");                                 // write the separator
    emitter.label("__rt_fputcsv_field");
    emitter.instruction("lsl x11, x26, #4");                                    // string slots are 16 bytes
    emitter.instruction("add x11, x20, x11");                                   // slot address before the header skip
    emitter.instruction("ldr x12, [x11, #24]");                                 // field pointer
    emitter.instruction("ldr x13, [x11, #32]");                                 // field length
    emitter.instruction("mov x9, #0");                                          // scan index
    emitter.label("__rt_fputcsv_scan");
    emitter.instruction("cmp x9, x13");                                         // scanned the whole field?
    emitter.instruction("b.hs __rt_fputcsv_plain");                             // nothing forces an enclosure
    emitter.instruction("ldrb w10, [x12, x9]");                                 // field byte
    emitter.instruction("cmp w10, w16");                                        // the separator forces an enclosure
    emitter.instruction("b.eq __rt_fputcsv_quoted");                            // enclose the field
    emitter.instruction("cmp w10, w14");                                        // the enclosure forces an enclosure
    emitter.instruction("b.eq __rt_fputcsv_quoted");                            // enclose the field
    emitter.instruction("cmp w10, w15");                                        // the escape byte forces an enclosure
    emitter.instruction("b.eq __rt_fputcsv_quoted");                            // enclose the field
    emitter.instruction("cmp w10, #10");                                        // \n forces an enclosure
    emitter.instruction("b.eq __rt_fputcsv_quoted");                            // enclose the field
    emitter.instruction("cmp w10, #13");                                        // \r forces an enclosure
    emitter.instruction("b.eq __rt_fputcsv_quoted");                            // enclose the field
    emitter.instruction("cmp w10, #9");                                         // \t forces an enclosure
    emitter.instruction("b.eq __rt_fputcsv_quoted");                            // enclose the field
    emitter.instruction("cmp w10, #32");                                        // a space forces an enclosure
    emitter.instruction("b.eq __rt_fputcsv_quoted");                            // enclose the field
    emitter.instruction("add x9, x9, #1");                                      // next byte
    emitter.instruction("b __rt_fputcsv_scan");                                 // keep scanning

    // -- plain field: copy verbatim --
    emitter.label("__rt_fputcsv_plain");
    emitter.instruction("mov x9, #0");                                          // copy index
    emitter.label("__rt_fputcsv_plain_copy");
    emitter.instruction("cmp x9, x13");                                         // copied the whole field?
    emitter.instruction("b.hs __rt_fputcsv_next");                              // move to the next field
    emitter.instruction("ldrb w10, [x12, x9]");                                 // field byte
    emitter.instruction("strb w10, [x25], #1");                                 // copy it into the record
    emitter.instruction("add x9, x9, #1");                                      // next byte
    emitter.instruction("b __rt_fputcsv_plain_copy");                           // keep copying

    // -- enclosed field: double enclosures that no escape byte protects --
    emitter.label("__rt_fputcsv_quoted");
    emitter.instruction("strb w14, [x25], #1");                                 // opening enclosure
    emitter.instruction("mov x9, #0");                                          // copy index
    emitter.instruction("mov x11, #0");                                         // no escape byte pending
    emitter.label("__rt_fputcsv_qloop");
    emitter.instruction("cmp x9, x13");                                         // copied the whole field?
    emitter.instruction("b.hs __rt_fputcsv_qdone");                             // close the enclosure
    emitter.instruction("ldrb w10, [x12, x9]");                                 // field byte
    emitter.instruction("cmp w10, w15");                                        // is it the escape byte?
    emitter.instruction("b.ne __rt_fputcsv_q_not_esc");                         // test for an enclosure
    emitter.instruction("mov x11, #1");                                         // the next enclosure is protected
    emitter.instruction("b __rt_fputcsv_q_emit");                               // write the escape byte
    emitter.label("__rt_fputcsv_q_not_esc");
    emitter.instruction("cbnz x11, __rt_fputcsv_q_clear");                      // a protected byte is not doubled
    emitter.instruction("cmp w10, w14");                                        // is it an enclosure?
    emitter.instruction("b.ne __rt_fputcsv_q_clear");                           // ordinary byte
    emitter.instruction("strb w14, [x25], #1");                                 // double the enclosure
    emitter.instruction("b __rt_fputcsv_q_emit");                               // then write it
    emitter.label("__rt_fputcsv_q_clear");
    emitter.instruction("mov x11, #0");                                         // no escape byte pending
    emitter.label("__rt_fputcsv_q_emit");
    emitter.instruction("strb w10, [x25], #1");                                 // write the field byte
    emitter.instruction("add x9, x9, #1");                                      // next byte
    emitter.instruction("b __rt_fputcsv_qloop");                                // keep copying
    emitter.label("__rt_fputcsv_qdone");
    emitter.instruction("strb w14, [x25], #1");                                 // closing enclosure
    emitter.label("__rt_fputcsv_next");
    emitter.instruction("add x26, x26, #1");                                    // next field
    emitter.instruction("b __rt_fputcsv_loop");                                 // format it

    // -- append the line ending, write once, release the record --
    emitter.label("__rt_fputcsv_eol");
    emitter.instruction("mov x9, #0");                                          // eol copy index
    emitter.label("__rt_fputcsv_eol_copy");
    emitter.instruction("cmp x9, x23");                                         // copied the whole eol?
    emitter.instruction("b.hs __rt_fputcsv_write");                             // write the record
    emitter.instruction("ldrb w10, [x22, x9]");                                 // eol byte
    emitter.instruction("strb w10, [x25], #1");                                 // append it
    emitter.instruction("add x9, x9, #1");                                      // next byte
    emitter.instruction("b __rt_fputcsv_eol_copy");                             // keep copying
    emitter.label("__rt_fputcsv_write");
    emitter.instruction("mov x0, x19");                                         // stream fd
    emitter.instruction("mov x1, x24");                                         // record bytes
    emitter.instruction("sub x2, x25, x24");                                    // record length
    emitter.instruction("bl __rt_fd_write");                                    // one wrapper-aware write
    emitter.instruction("mov x26, x0");                                         // keep the written byte count
    emitter.instruction("mov x0, x24");                                         // record block
    emitter.instruction("bl __rt_heap_free");                                   // release the record block
    // -- a failed raw write turns the record into PHP's notice + false --
    abi::emit_load_symbol_to_reg(emitter, "x10", FD_WRITE_ERRNO_SYMBOL, 0);
    emitter.instruction("cbz x10, __rt_fputcsv_ok");                            // the record reached the descriptor
    abi::emit_store_reg_to_symbol(emitter, "x10", WRITE_ERRNO_SYMBOL, 0);
    abi::emit_load_symbol_to_reg(emitter, "x10", FD_WRITE_LEN_SYMBOL, 0);
    abi::emit_store_reg_to_symbol(emitter, "x10", WRITE_LEN_SYMBOL, 0);
    abi::emit_store_reg_to_symbol(emitter, "x19", WRITE_FD_SYMBOL, 0);
    emitter.instruction("mov x26, #-1");                                        // negative result: the lowering emits the notice and boxes false
    emitter.instruction("b __rt_fputcsv_return");                               // keep the published failure record
    emitter.label("__rt_fputcsv_ok");
    // -- the raw write did not fail: drop any errno a wrapper's nested fwrite() left behind,
    //    so a negative wrapper total is reported as plain false without a stale notice --
    abi::emit_store_zero_to_symbol(emitter, WRITE_ERRNO_SYMBOL, 0);
    emitter.label("__rt_fputcsv_return");
    emitter.instruction("mov x0, x26");                                         // return the written byte count (or -1)
    emitter.instruction("ldp x19, x20, [sp, #0]");                              // restore callee-saved x19/x20
    emitter.instruction("ldp x21, x22, [sp, #16]");                             // restore callee-saved x21/x22
    emitter.instruction("ldp x23, x24, [sp, #32]");                             // restore callee-saved x23/x24
    emitter.instruction("ldp x25, x26, [sp, #48]");                             // restore callee-saved x25/x26
    emitter.instruction("ldr x27, [sp, #64]");                                  // restore callee-saved x27
    emitter.instruction("ldp x29, x30, [sp, #80]");                             // restore frame pointer and return address
    emitter.instruction("add sp, sp, #96");                                     // release the fputcsv frame
    emitter.instruction("ret");                                                 // return the written byte count
}

/// x86_64 variant of [`emit_fputcsv`].
///
/// Register plan: `rbx` = array, `r12` = controls, `r13` = record base, `r14` = record
/// cursor, `r15` = field count; `[rbp-48]` fd, `[rbp-56]`/`[rbp-64]` eol. The field loop
/// makes no calls, so `rdi` (field index), `rsi`/`rcx` (field), `r8` (enclosure), `r9`
/// (escape), and `r10`/`r11` stay live across it.
fn emit_fputcsv_linux_x86_64(emitter: &mut Emitter) {
    emitter.blank();
    emitter.comment("--- runtime: fputcsv ---");
    emitter.label_global("__rt_fputcsv");
    emitter.instruction("push rbp");                                            // preserve the caller frame pointer
    emitter.instruction("mov rbp, rsp");                                        // establish the fputcsv frame
    emitter.instruction("push rbx");                                            // preserve callee-saved rbx
    emitter.instruction("push r12");                                            // preserve callee-saved r12
    emitter.instruction("push r13");                                            // preserve callee-saved r13
    emitter.instruction("push r14");                                            // preserve callee-saved r14
    emitter.instruction("push r15");                                            // preserve callee-saved r15
    emitter.instruction("sub rsp, 24");                                         // reserve aligned fd/eol slots
    emitter.instruction("mov QWORD PTR [rbp - 48], rdi");                       // keep the stream fd
    emitter.instruction("mov rbx, rsi");                                        // keep the fields array
    emitter.instruction("mov r12, rdx");                                        // keep the packed controls
    emitter.instruction("mov QWORD PTR [rbp - 56], rcx");                       // keep the eol pointer
    emitter.instruction("mov QWORD PTR [rbp - 64], r8");                        // keep the eol length
    emitter.instruction("mov r15, QWORD PTR [rbx]");                            // field count from the array header
    abi::emit_store_zero_to_symbol(emitter, FD_WRITE_ERRNO_SYMBOL, 0);
    abi::emit_store_zero_to_symbol(emitter, FD_WRITE_LEN_SYMBOL, 0);

    // -- worst case: every field doubled plus two enclosures and a separator --
    emitter.instruction("lea rax, [r8 + 1]");                                   // eol bytes plus one spare byte
    emitter.instruction("xor ecx, ecx");                                        // sizing index
    emitter.label("__rt_fputcsv_size_x86");
    emitter.instruction("cmp rcx, r15");                                        // sized every field?
    emitter.instruction("jae __rt_fputcsv_alloc_x86");                          // allocate the record block
    emitter.instruction("mov rdx, rcx");                                        // field index
    emitter.instruction("shl rdx, 4");                                          // string slots are 16 bytes
    emitter.instruction("mov rdx, QWORD PTR [rbx + rdx + 32]");                 // field length
    emitter.instruction("lea rax, [rax + rdx * 2 + 3]");                        // doubled bytes, enclosures, separator
    emitter.instruction("add rcx, 1");                                          // next field
    emitter.instruction("jmp __rt_fputcsv_size_x86");                           // keep sizing
    emitter.label("__rt_fputcsv_alloc_x86");
    emitter.instruction("call __rt_heap_alloc");                                // allocate the record block
    emitter.instruction("mov r13, rax");                                        // record base
    emitter.instruction("mov r14, rax");                                        // record cursor
    emitter.instruction("mov r8, r12");                                         // packed controls
    emitter.instruction("shr r8, 8");                                           // move the enclosure down
    emitter.instruction("and r8d, 0xff");                                       // enclosure byte
    emitter.instruction("mov r9, r12");                                         // packed controls
    emitter.instruction("shr r9, 16");                                          // escape byte (256 = none)
    emitter.instruction("xor edi, edi");                                        // first field

    // -- one field per iteration --
    emitter.label("__rt_fputcsv_loop_x86");
    emitter.instruction("cmp rdi, r15");                                        // formatted every field?
    emitter.instruction("jae __rt_fputcsv_eol_x86");                            // append the line ending
    emitter.instruction("test rdi, rdi");                                       // is this the first field?
    emitter.instruction("jz __rt_fputcsv_field_x86");                           // no separator before it
    emitter.instruction("mov BYTE PTR [r14], r12b");                            // write the separator
    emitter.instruction("add r14, 1");                                          // advance the record cursor
    emitter.label("__rt_fputcsv_field_x86");
    emitter.instruction("mov rdx, rdi");                                        // field index
    emitter.instruction("shl rdx, 4");                                          // string slots are 16 bytes
    emitter.instruction("mov rsi, QWORD PTR [rbx + rdx + 24]");                 // field pointer
    emitter.instruction("mov rcx, QWORD PTR [rbx + rdx + 32]");                 // field length
    emitter.instruction("xor r10d, r10d");                                      // scan index
    emitter.label("__rt_fputcsv_scan_x86");
    emitter.instruction("cmp r10, rcx");                                        // scanned the whole field?
    emitter.instruction("jae __rt_fputcsv_plain_x86");                          // nothing forces an enclosure
    emitter.instruction("movzx eax, BYTE PTR [rsi + r10]");                     // field byte
    emitter.instruction("cmp al, r12b");                                        // the separator forces an enclosure
    emitter.instruction("je __rt_fputcsv_quoted_x86");                          // enclose the field
    emitter.instruction("cmp eax, r8d");                                        // the enclosure forces an enclosure
    emitter.instruction("je __rt_fputcsv_quoted_x86");                          // enclose the field
    emitter.instruction("cmp rax, r9");                                         // the escape byte forces an enclosure
    emitter.instruction("je __rt_fputcsv_quoted_x86");                          // enclose the field
    emitter.instruction("cmp eax, 10");                                         // \n forces an enclosure
    emitter.instruction("je __rt_fputcsv_quoted_x86");                          // enclose the field
    emitter.instruction("cmp eax, 13");                                         // \r forces an enclosure
    emitter.instruction("je __rt_fputcsv_quoted_x86");                          // enclose the field
    emitter.instruction("cmp eax, 9");                                          // \t forces an enclosure
    emitter.instruction("je __rt_fputcsv_quoted_x86");                          // enclose the field
    emitter.instruction("cmp eax, 32");                                         // a space forces an enclosure
    emitter.instruction("je __rt_fputcsv_quoted_x86");                          // enclose the field
    emitter.instruction("add r10, 1");                                          // next byte
    emitter.instruction("jmp __rt_fputcsv_scan_x86");                           // keep scanning

    // -- plain field: copy verbatim --
    emitter.label("__rt_fputcsv_plain_x86");
    emitter.instruction("xor r10d, r10d");                                      // copy index
    emitter.label("__rt_fputcsv_plain_copy_x86");
    emitter.instruction("cmp r10, rcx");                                        // copied the whole field?
    emitter.instruction("jae __rt_fputcsv_next_x86");                           // move to the next field
    emitter.instruction("movzx eax, BYTE PTR [rsi + r10]");                     // field byte
    emitter.instruction("mov BYTE PTR [r14], al");                              // copy it into the record
    emitter.instruction("add r14, 1");                                          // advance the record cursor
    emitter.instruction("add r10, 1");                                          // next byte
    emitter.instruction("jmp __rt_fputcsv_plain_copy_x86");                     // keep copying

    // -- enclosed field: double enclosures that no escape byte protects --
    emitter.label("__rt_fputcsv_quoted_x86");
    emitter.instruction("mov BYTE PTR [r14], r8b");                             // opening enclosure
    emitter.instruction("add r14, 1");                                          // advance the record cursor
    emitter.instruction("xor r10d, r10d");                                      // copy index
    emitter.instruction("xor r11d, r11d");                                      // no escape byte pending
    emitter.label("__rt_fputcsv_qloop_x86");
    emitter.instruction("cmp r10, rcx");                                        // copied the whole field?
    emitter.instruction("jae __rt_fputcsv_qdone_x86");                          // close the enclosure
    emitter.instruction("movzx eax, BYTE PTR [rsi + r10]");                     // field byte
    emitter.instruction("cmp rax, r9");                                         // is it the escape byte?
    emitter.instruction("jne __rt_fputcsv_q_not_esc_x86");                      // test for an enclosure
    emitter.instruction("mov r11d, 1");                                         // the next enclosure is protected
    emitter.instruction("jmp __rt_fputcsv_q_emit_x86");                         // write the escape byte
    emitter.label("__rt_fputcsv_q_not_esc_x86");
    emitter.instruction("test r11, r11");                                       // is an escape byte pending?
    emitter.instruction("jnz __rt_fputcsv_q_clear_x86");                        // a protected byte is not doubled
    emitter.instruction("cmp eax, r8d");                                        // is it an enclosure?
    emitter.instruction("jne __rt_fputcsv_q_clear_x86");                        // ordinary byte
    emitter.instruction("mov BYTE PTR [r14], r8b");                             // double the enclosure
    emitter.instruction("add r14, 1");                                          // advance the record cursor
    emitter.instruction("jmp __rt_fputcsv_q_emit_x86");                         // then write it
    emitter.label("__rt_fputcsv_q_clear_x86");
    emitter.instruction("xor r11d, r11d");                                      // no escape byte pending
    emitter.label("__rt_fputcsv_q_emit_x86");
    emitter.instruction("mov BYTE PTR [r14], al");                              // write the field byte
    emitter.instruction("add r14, 1");                                          // advance the record cursor
    emitter.instruction("add r10, 1");                                          // next byte
    emitter.instruction("jmp __rt_fputcsv_qloop_x86");                          // keep copying
    emitter.label("__rt_fputcsv_qdone_x86");
    emitter.instruction("mov BYTE PTR [r14], r8b");                             // closing enclosure
    emitter.instruction("add r14, 1");                                          // advance the record cursor
    emitter.label("__rt_fputcsv_next_x86");
    emitter.instruction("add rdi, 1");                                          // next field
    emitter.instruction("jmp __rt_fputcsv_loop_x86");                           // format it

    // -- append the line ending, write once, release the record --
    emitter.label("__rt_fputcsv_eol_x86");
    emitter.instruction("mov rsi, QWORD PTR [rbp - 56]");                       // eol pointer
    emitter.instruction("mov rcx, QWORD PTR [rbp - 64]");                       // eol length
    emitter.instruction("xor r10d, r10d");                                      // eol copy index
    emitter.label("__rt_fputcsv_eol_copy_x86");
    emitter.instruction("cmp r10, rcx");                                        // copied the whole eol?
    emitter.instruction("jae __rt_fputcsv_write_x86");                          // write the record
    emitter.instruction("movzx eax, BYTE PTR [rsi + r10]");                     // eol byte
    emitter.instruction("mov BYTE PTR [r14], al");                              // append it
    emitter.instruction("add r14, 1");                                          // advance the record cursor
    emitter.instruction("add r10, 1");                                          // next byte
    emitter.instruction("jmp __rt_fputcsv_eol_copy_x86");                       // keep copying
    emitter.label("__rt_fputcsv_write_x86");
    emitter.instruction("mov rdi, QWORD PTR [rbp - 48]");                       // stream fd
    emitter.instruction("mov rsi, r13");                                        // record bytes
    emitter.instruction("mov rdx, r14");                                        // record cursor
    emitter.instruction("sub rdx, r13");                                        // record length
    emitter.instruction("call __rt_fd_write");                                  // one wrapper-aware write
    emitter.instruction("mov r15, rax");                                        // keep the written byte count
    emitter.instruction("mov rax, r13");                                        // record block
    emitter.instruction("call __rt_heap_free");                                 // release the record block
    // -- a failed raw write turns the record into PHP's notice + false --
    abi::emit_load_symbol_to_reg(emitter, "r10", FD_WRITE_ERRNO_SYMBOL, 0);
    emitter.instruction("test r10, r10");                                       // did the raw write fail for real?
    emitter.instruction("jz __rt_fputcsv_ok_x86");                              // the record reached the descriptor
    abi::emit_store_reg_to_symbol(emitter, "r10", WRITE_ERRNO_SYMBOL, 0);
    abi::emit_load_symbol_to_reg(emitter, "r10", FD_WRITE_LEN_SYMBOL, 0);
    abi::emit_store_reg_to_symbol(emitter, "r10", WRITE_LEN_SYMBOL, 0);
    emitter.instruction("mov r10, QWORD PTR [rbp - 48]");                       // descriptor the record targeted
    abi::emit_store_reg_to_symbol(emitter, "r10", WRITE_FD_SYMBOL, 0);
    emitter.instruction("mov r15, -1");                                         // negative result: the lowering emits the notice and boxes false
    emitter.instruction("jmp __rt_fputcsv_return_x86");                         // keep the published failure record
    emitter.label("__rt_fputcsv_ok_x86");
    // -- the raw write did not fail: drop any errno a wrapper's nested fwrite() left behind,
    //    so a negative wrapper total is reported as plain false without a stale notice --
    abi::emit_store_zero_to_symbol(emitter, WRITE_ERRNO_SYMBOL, 0);
    emitter.label("__rt_fputcsv_return_x86");
    emitter.instruction("mov rax, r15");                                        // return the written byte count (or -1)
    emitter.instruction("add rsp, 24");                                         // release the fd/eol slots
    emitter.instruction("pop r15");                                             // restore callee-saved r15
    emitter.instruction("pop r14");                                             // restore callee-saved r14
    emitter.instruction("pop r13");                                             // restore callee-saved r13
    emitter.instruction("pop r12");                                             // restore callee-saved r12
    emitter.instruction("pop rbx");                                             // restore callee-saved rbx
    emitter.instruction("pop rbp");                                             // restore the caller frame pointer
    emitter.instruction("ret");                                                 // return the written byte count
}
