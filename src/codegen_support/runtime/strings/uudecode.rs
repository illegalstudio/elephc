//! Purpose:
//! Emits the `__rt_convert_uudecode` runtime helper for the PHP `convert_uudecode` builtin.
//!
//! Called from:
//! - `crate::codegen_support::runtime::emitters::emit_runtime()` via
//!   `crate::codegen_support::runtime::strings`.
//!
//! Key details:
//! - The source arrives in `x1`/`x2` (AArch64) or `rax`/`rdx` (x86_64) and the decoded bytes
//!   leave in the same pair, with a status in `x0` / `rcx`: 0 success, 1 not a valid
//!   uuencoded string. The caller raises the warning and returns `false`; a runtime helper
//!   must not run a user error handler with a reservation open. On failure the unpublished
//!   reservation is handed to `__rt_heap_free_safe`, which frees a heap-backed block and
//!   ignores scratch.
//! - The walk is php-src's `php_uudecode()`: each line opens with its byte count
//!   (`(c - 32) & 63`), spans 60 characters for a full 45-byte line and
//!   `floor(count * 1.33)` otherwise, and is decoded four characters at a time. A zero
//!   count or a short line ends the data. `floor(count * 1.33)` is computed as
//!   `(count * 133 * 5243) >> 19`, which is exact for every count up to 63.
//! - Every line decodes at least its announced byte count, so the result is the first
//!   `total` decoded bytes and php-src's tail fix-up can never apply.
//! - Four source characters yield three bytes, so the source length bounds the result.

use crate::codegen_support::emit::Emitter;
use crate::codegen_support::platform::Arch;

/// Emits `__rt_convert_uudecode` for the active target.
pub fn emit_convert_uudecode(emitter: &mut Emitter) {
    if emitter.target.arch == Arch::X86_64 {
        emit_convert_uudecode_linux_x86_64(emitter);
        return;
    }
    emit_convert_uudecode_aarch64(emitter);
}

/// Emits the AArch64 load of the six-bit value at `[x1, #offset]` into `dst`.
fn emit_sextet_load_aarch64(e: &mut Emitter, dst: &str, offset: usize) {
    e.instruction(&format!("ldrb {dst}, [x1, #{offset}]"));                     // load one encoded character
    e.instruction(&format!("sub {dst}, {dst}, #32"));                           // remove the printable bias
    e.instruction(&format!("and {dst}, {dst}, #0x3F"));                         // keep its six bits
}

/// Emits the AArch64 `__rt_convert_uudecode` helper.
///
/// Registers: `x1` = source cursor, `x2` = source length, `x11` = source end, `x9`/`x10` =
/// destination cursor and start, `x12` = announced byte total, `x13` = current line's byte
/// count, `x14` = line end, `w3`..`w6` = the group's sextets, `w7`/`x15` = scratch.
fn emit_convert_uudecode_aarch64(e: &mut Emitter) {
    e.blank();
    e.comment("--- runtime: convert_uudecode ---");
    e.label_global("__rt_convert_uudecode");

    e.instruction("cbnz x2, __rt_convert_uudecode_start");                      // an empty string is not valid uuencoded data
    e.instruction("mov x0, #1");                                                // report the invalid input
    e.instruction("ret");                                                       // nothing was reserved

    e.label("__rt_convert_uudecode_start");
    e.instruction("sub sp, sp, #32");                                           // allocate spill space for the borrowed source string
    e.instruction("stp x29, x30, [sp, #16]");                                   // save the frame pointer and return address
    e.instruction("add x29, sp, #16");                                          // establish the helper frame pointer
    e.instruction("stp x1, x2, [sp]");                                          // save the source across the reservation
    e.instruction("mov x0, x2");                                                // the result is shorter than the source
    e.instruction("bl __rt_concat_reserve");                                    // reserve scratch or heap storage for the result
    e.instruction("mov x9, x0");                                                // destination cursor
    e.instruction("mov x10, x0");                                               // result start
    e.instruction("ldp x1, x2, [sp]");                                          // reload the source
    e.instruction("add x11, x1, x2");                                           // source end
    e.instruction("mov x12, #0");                                               // announced byte total

    // -- one encoded line --
    e.label("__rt_convert_uudecode_line");
    e.instruction("cmp x1, x11");                                               // was every source byte consumed?
    e.instruction("b.hs __rt_convert_uudecode_finish");                         // publish what was decoded
    e.instruction("ldrb w13, [x1], #1");                                        // load the line's length character and consume it
    e.instruction("sub w13, w13, #32");                                         // remove the printable bias
    e.instruction("and w13, w13, #0x3F");                                       // byte count of the line
    e.instruction("cbz w13, __rt_convert_uudecode_finish");                     // a zero count ends the data
    e.instruction("cmp x13, x2");                                               // can the source hold that many bytes at all?
    e.instruction("b.hi __rt_convert_uudecode_fail");                           // no: the data is invalid
    e.instruction("add x12, x12, x13");                                         // accumulate the announced total
    e.instruction("mov w14, #60");                                              // a full 45-byte line spans 60 characters
    e.instruction("cmp w13, #45");                                              // is it a full line?
    e.instruction("b.eq __rt_convert_uudecode_span");                           // keep the fixed span
    e.instruction("mov w15, #133");                                             // numerator of the 1.33 factor
    e.instruction("mul w14, w13, w15");                                         // count * 133
    e.instruction("mov w15, #5243");                                            // reciprocal of 100, scaled by 2^19
    e.instruction("mul w14, w14, w15");                                         // scale for the division
    e.instruction("lsr w14, w14, #19");                                         // floor(count * 1.33)
    e.label("__rt_convert_uudecode_span");
    e.instruction("add x14, x1, x14");                                          // end of the line's characters
    e.instruction("cmp x14, x11");                                              // does the line fit the source?
    e.instruction("b.hi __rt_convert_uudecode_fail");                           // no: the data is invalid

    // -- four characters become three bytes --
    e.label("__rt_convert_uudecode_group");
    e.instruction("cmp x1, x14");                                               // is the line complete?
    e.instruction("b.hs __rt_convert_uudecode_line_done");                      // decide whether more lines follow
    e.instruction("add x15, x1, #4");                                           // a group needs four characters
    e.instruction("cmp x15, x11");                                              // are they available?
    e.instruction("b.hi __rt_convert_uudecode_fail");                           // no: the data is invalid
    emit_sextet_load_aarch64(e, "w3", 0);
    emit_sextet_load_aarch64(e, "w4", 1);
    emit_sextet_load_aarch64(e, "w5", 2);
    emit_sextet_load_aarch64(e, "w6", 3);
    e.instruction("lsl w7, w3, #2");                                            // six bits of the first character
    e.instruction("orr w7, w7, w4, lsr #4");                                    // plus the top two of the second
    e.instruction("strb w7, [x9], #1");                                         // first decoded byte
    e.instruction("lsl w7, w4, #4");                                            // low four bits of the second character
    e.instruction("orr w7, w7, w5, lsr #2");                                    // plus the top four of the third
    e.instruction("strb w7, [x9], #1");                                         // second decoded byte
    e.instruction("lsl w7, w5, #6");                                            // low two bits of the third character
    e.instruction("orr w7, w7, w6");                                            // plus the fourth character
    e.instruction("strb w7, [x9], #1");                                         // third decoded byte
    e.instruction("add x1, x1, #4");                                            // consume the group
    e.instruction("b __rt_convert_uudecode_group");                             // decode the next group

    e.label("__rt_convert_uudecode_line_done");
    e.instruction("cmp w13, #45");                                              // was it a full line?
    e.instruction("b.lo __rt_convert_uudecode_finish");                         // a short line ends the data
    e.instruction("add x1, x1, #1");                                            // skip the line feed
    e.instruction("b __rt_convert_uudecode_line");                              // decode the next line

    e.label("__rt_convert_uudecode_finish");
    e.instruction("mov x1, x10");                                               // result pointer
    e.instruction("mov x2, x12");                                               // the announced total is the result length
    e.instruction("bl __rt_concat_publish");                                    // advance the scratch offset for a scratch-backed result
    e.instruction("mov x0, #0");                                                // report success
    e.instruction("ldp x29, x30, [sp, #16]");                                   // restore the frame pointer and return address
    e.instruction("add sp, sp, #32");                                           // release the helper frame
    e.instruction("ret");                                                       // return the decoded bytes
    e.label("__rt_convert_uudecode_fail");
    e.instruction("mov x0, x10");                                               // the reservation was never published
    e.instruction("bl __rt_heap_free_safe");                                    // release it when it is heap-backed; scratch is simply reused
    e.instruction("mov x0, #1");                                                // report the invalid input
    e.instruction("ldp x29, x30, [sp, #16]");                                   // restore the frame pointer and return address
    e.instruction("add sp, sp, #32");                                           // release the helper frame
    e.instruction("ret");                                                       // return without a result
}

/// Emits the x86_64 load of the six-bit value at `[rsi + offset]` into `dst`.
fn emit_sextet_load_x86_64(e: &mut Emitter, dst: &str, offset: usize) {
    e.instruction(&format!("movzx {dst}, BYTE PTR [rsi + {offset}]"));          // load one encoded character
    e.instruction(&format!("sub {dst}, 32"));                                   // remove the printable bias
    e.instruction(&format!("and {dst}, 63"));                                   // keep its six bits
}

/// Emits the x86_64 SysV `__rt_convert_uudecode` helper.
///
/// Registers: `rsi` = source cursor, `rdi` = source end, `r9` = destination cursor, `r8` =
/// current line's byte count, `r10` = line end, `eax`/`ecx`/`edx` = sextet scratch. The
/// source length, the result start and the announced total live in the frame.
fn emit_convert_uudecode_linux_x86_64(e: &mut Emitter) {
    e.blank();
    e.comment("--- runtime: convert_uudecode ---");
    e.label_global("__rt_convert_uudecode");

    e.instruction("test rdx, rdx");                                             // an empty string is not valid uuencoded data
    e.instruction("jnz __rt_convert_uudecode_start_linux_x86_64");              // decode a non-empty source
    e.instruction("mov ecx, 1");                                                // report the invalid input
    e.instruction("ret");                                                       // nothing was reserved

    e.label("__rt_convert_uudecode_start_linux_x86_64");
    e.instruction("push rbp");                                                  // preserve the caller frame pointer
    e.instruction("mov rbp, rsp");                                              // establish the helper frame
    e.instruction("sub rsp, 32");                                               // reserve aligned spill slots
    e.instruction("mov QWORD PTR [rbp - 8], rax");                              // save the source pointer across the reservation
    e.instruction("mov QWORD PTR [rbp - 16], rdx");                             // keep the source length for the whole helper
    e.instruction("mov rax, rdx");                                              // the result is shorter than the source
    e.instruction("call __rt_concat_reserve");                                  // reserve scratch or heap storage for the result
    e.instruction("mov r9, rax");                                               // destination cursor
    e.instruction("mov rsi, QWORD PTR [rbp - 8]");                              // source cursor
    e.instruction("mov rdi, QWORD PTR [rbp - 16]");                             // source length
    e.instruction("add rdi, rsi");                                              // source end
    e.instruction("mov QWORD PTR [rbp - 8], rax");                              // keep the result start in the freed slot
    e.instruction("mov QWORD PTR [rbp - 24], 0");                               // announced byte total

    // -- one encoded line --
    e.label("__rt_convert_uudecode_line_linux_x86_64");
    e.instruction("cmp rsi, rdi");                                              // was every source byte consumed?
    e.instruction("jae __rt_convert_uudecode_finish_linux_x86_64");             // publish what was decoded
    e.instruction("movzx r8d, BYTE PTR [rsi]");                                 // load the line's length character
    e.instruction("add rsi, 1");                                                // consume it
    e.instruction("sub r8d, 32");                                               // remove the printable bias
    e.instruction("and r8d, 63");                                               // byte count of the line
    e.instruction("jz __rt_convert_uudecode_finish_linux_x86_64");              // a zero count ends the data
    e.instruction("cmp r8, QWORD PTR [rbp - 16]");                              // can the source hold that many bytes at all?
    e.instruction("ja __rt_convert_uudecode_fail_linux_x86_64");                // no: the data is invalid
    e.instruction("add QWORD PTR [rbp - 24], r8");                              // accumulate the announced total
    e.instruction("mov r10d, 60");                                              // a full 45-byte line spans 60 characters
    e.instruction("cmp r8d, 45");                                               // is it a full line?
    e.instruction("je __rt_convert_uudecode_span_linux_x86_64");                // keep the fixed span
    e.instruction("imul r10d, r8d, 133");                                       // count * 133
    e.instruction("imul r10d, r10d, 5243");                                     // scale by the reciprocal of 100
    e.instruction("shr r10d, 19");                                              // floor(count * 1.33)
    e.label("__rt_convert_uudecode_span_linux_x86_64");
    e.instruction("add r10, rsi");                                              // end of the line's characters
    e.instruction("cmp r10, rdi");                                              // does the line fit the source?
    e.instruction("ja __rt_convert_uudecode_fail_linux_x86_64");                // no: the data is invalid

    // -- four characters become three bytes --
    e.label("__rt_convert_uudecode_group_linux_x86_64");
    e.instruction("cmp rsi, r10");                                              // is the line complete?
    e.instruction("jae __rt_convert_uudecode_line_done_linux_x86_64");          // decide whether more lines follow
    e.instruction("lea rax, [rsi + 4]");                                        // a group needs four characters
    e.instruction("cmp rax, rdi");                                              // are they available?
    e.instruction("ja __rt_convert_uudecode_fail_linux_x86_64");                // no: the data is invalid
    emit_sextet_load_x86_64(e, "eax", 0);
    emit_sextet_load_x86_64(e, "ecx", 1);
    e.instruction("shl eax, 2");                                                // six bits of the first character
    e.instruction("mov edx, ecx");                                              // copy the second character
    e.instruction("shr edx, 4");                                                // its top two bits
    e.instruction("or eax, edx");                                               // join both parts
    e.instruction("mov BYTE PTR [r9], al");                                     // first decoded byte
    emit_sextet_load_x86_64(e, "eax", 2);
    e.instruction("shl ecx, 4");                                                // low four bits of the second character
    e.instruction("mov edx, eax");                                              // copy the third character
    e.instruction("shr edx, 2");                                                // its top four bits
    e.instruction("or ecx, edx");                                               // join both parts
    e.instruction("mov BYTE PTR [r9 + 1], cl");                                 // second decoded byte
    emit_sextet_load_x86_64(e, "ecx", 3);
    e.instruction("shl eax, 6");                                                // low two bits of the third character
    e.instruction("or eax, ecx");                                               // plus the fourth character
    e.instruction("mov BYTE PTR [r9 + 2], al");                                 // third decoded byte
    e.instruction("add r9, 3");                                                 // advance the destination cursor
    e.instruction("add rsi, 4");                                                // consume the group
    e.instruction("jmp __rt_convert_uudecode_group_linux_x86_64");              // decode the next group

    e.label("__rt_convert_uudecode_line_done_linux_x86_64");
    e.instruction("cmp r8d, 45");                                               // was it a full line?
    e.instruction("jb __rt_convert_uudecode_finish_linux_x86_64");              // a short line ends the data
    e.instruction("add rsi, 1");                                                // skip the line feed
    e.instruction("jmp __rt_convert_uudecode_line_linux_x86_64");               // decode the next line

    e.label("__rt_convert_uudecode_finish_linux_x86_64");
    e.instruction("mov rax, QWORD PTR [rbp - 8]");                              // result pointer
    e.instruction("mov rdx, QWORD PTR [rbp - 24]");                             // the announced total is the result length
    e.instruction("call __rt_concat_publish");                                  // advance the scratch offset for a scratch-backed result
    e.instruction("xor ecx, ecx");                                              // report success
    e.instruction("add rsp, 32");                                               // release the spill slots
    e.instruction("pop rbp");                                                   // restore the caller frame pointer
    e.instruction("ret");                                                       // return the decoded bytes
    e.label("__rt_convert_uudecode_fail_linux_x86_64");
    e.instruction("mov rax, QWORD PTR [rbp - 8]");                              // the reservation was never published
    e.instruction("call __rt_heap_free_safe");                                  // release it when it is heap-backed; scratch is simply reused
    e.instruction("mov ecx, 1");                                                // report the invalid input
    e.instruction("add rsp, 32");                                               // release the spill slots
    e.instruction("pop rbp");                                                   // restore the caller frame pointer
    e.instruction("ret");                                                       // return without a result
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::codegen_support::platform::Target;

    /// Verifies the integer form of `floor(count * 1.33)` and the per-line decode bound.
    #[test]
    fn line_span_arithmetic_matches_php() {
        for count in 1u32..64 {
            let span = (count * 133 * 5243) >> 19;
            assert_eq!(span, (f64::from(count) * 1.33).floor() as u32, "count {count}");
            let characters = if count == 45 { 60 } else { span };
            assert!(characters.div_ceil(4) * 3 >= count, "count {count}");
        }
    }

    /// Verifies both targets emit the decoder with one reservation and both exits.
    #[test]
    fn convert_uudecode_is_emitted_on_all_targets() {
        for name in ["macos-aarch64", "linux-x86_64"] {
            let target = Target::parse(name).expect("supported target");
            let mut emitter = Emitter::new(target);
            emit_convert_uudecode(&mut emitter);
            let assembly = emitter.output();
            assert!(assembly.contains("__rt_convert_uudecode_fail"), "{name}: {assembly}");
            assert_eq!(assembly.matches("__rt_concat_reserve").count(), 1, "{name}");
        }
    }
}
