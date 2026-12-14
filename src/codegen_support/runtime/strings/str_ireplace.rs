//! Purpose:
//! Emits the `__rt_str_ireplace`, `__rt_sirepl_loop` runtime helper assembly for str ireplace.
//! Keeps PHP byte-string pointer/length behavior and target-specific ABI variants in one focused emitter.
//!
//! Called from:
//! - `crate::codegen_support::runtime::emitters::emit_runtime()` via `crate::codegen_support::runtime::strings`.
//!
//! Key details:
//! - String helpers scan or transform byte ranges and return target ABI pointer/length pairs for generated call sites.
//! - The destination is sized before the first store: at most `subject_len / search_len`
//!   replacements can fire, so `subject_len + (subject_len / search_len) * replacement_len`
//!   bounds the result. That bound goes through `__rt_concat_reserve`, so an expanding
//!   replacement falls back to heap storage instead of running off the end of the 64 KiB
//!   concat scratch buffer.

use crate::codegen_support::emit::Emitter;
use crate::codegen_support::platform::Arch;

/// Emits the `__rt_str_ireplace` runtime helper and its inner loop labels.
/// Dispatches to the x86_64 Linux variant when targeting that architecture;
/// emits an ARM64-compatible implementation inline for other targets.
///
/// # ABI
/// - ARM64: search in x1/x2, replace in x3/x4, subject in x5/x6; result returned in x1/x2.
/// - x86_64 Linux: search in rdi/rdx, replace in rsi/rcx, subject in r8/r9; result returned in rax/rdx.
/// Both variants reserve their destination through `__rt_concat_reserve` and publish the written
/// length through `__rt_concat_publish`, which advances `_concat_off` only for scratch results.
///
/// # Behavior
/// Performs a single left-to-right pass over the subject string, replacing each
/// case-insensitive occurrence of the search string with the replacement string.
/// The destination is sized up front, so oversized results use owned heap storage.
/// Clobbers every caller-saved register, because the reservation can reach `__rt_heap_alloc`.
/// Returns the result pointer/length pair for the generated call site.
pub fn emit_str_ireplace(emitter: &mut Emitter) {
    if emitter.target.arch == Arch::X86_64 {
        emit_str_ireplace_linux_x86_64(emitter);
        return;
    }

    // Same as str_replace but uses case-insensitive comparison.
    emitter.blank();
    emitter.comment("--- runtime: str_ireplace ---");
    emitter.label_global("__rt_str_ireplace");
    emitter.instruction("sub sp, sp, #80");                                     // allocate stack frame
    emitter.instruction("stp x29, x30, [sp, #64]");                             // save frame pointer and return address
    emitter.instruction("add x29, sp, #64");                                    // set frame pointer
    emitter.instruction("stp x1, x2, [sp]");                                    // save search ptr/len
    emitter.instruction("stp x3, x4, [sp, #16]");                               // save replace ptr/len
    emitter.instruction("stp x5, x6, [sp, #32]");                               // save subject ptr/len

    // -- reserve the bounded destination before the first store --
    emitter.instruction("mov x0, x6");                                          // an empty search never matches, so the subject length alone bounds the result
    emitter.instruction("cbz x2, __rt_sirepl_reserve");                         // skip the expansion arithmetic when the search string is empty
    emitter.instruction("udiv x9, x6, x2");                                     // at most subject_len / search_len replacements can fire
    emitter.instruction("umulh x10, x9, x4");                                   // capture the high half of the replacement-count * replacement-length product
    emitter.instruction("cbnz x10, __rt_sirepl_size_overflow");                 // reject a wrapped size instead of reserving a too-small destination
    emitter.instruction("mul x9, x9, x4");                                      // total replacement bytes the loop can ever emit
    emitter.instruction("adds x0, x6, x9");                                     // upper bound = subject length plus all emitted replacement bytes
    emitter.instruction("b.cs __rt_sirepl_size_overflow");                      // reject a wrapped bound instead of reserving a too-small destination
    emitter.label("__rt_sirepl_reserve");
    emitter.instruction("bl __rt_concat_reserve");                              // reserve scratch or heap storage for the replaced string
    emitter.instruction("mov x12, x0");                                         // destination pointer
    emitter.instruction("str x12, [sp, #48]");                                  // save result start
    // php's fourth argument is a by-reference COUNT of the replacements that fired, and it is the
    // loop that knows. The tally lives in the one free frame slot rather than a register, because
    // every register in this loop is reloaded from the frame on each pass. It leaves in `x0`,
    // which the string result (`x1`/`x2`) does not use.
    emitter.instruction("str xzr, [sp, #56]");                                  // no replacement has fired yet
    emitter.instruction("mov x13, #0");                                         // subject scan index

    emitter.label("__rt_sirepl_loop");
    emitter.instruction("ldp x5, x6, [sp, #32]");                               // reload subject
    emitter.instruction("cmp x13, x6");                                         // check if past end
    emitter.instruction("b.ge __rt_sirepl_done");                               // done scanning

    // -- case-insensitive match check --
    emitter.instruction("ldp x1, x2, [sp]");                                    // reload search
    emitter.instruction("cbz x2, __rt_sirepl_copy_byte");                       // empty search → no match
    emitter.instruction("sub x14, x6, x13");                                    // remaining in subject
    emitter.instruction("cmp x2, x14");                                         // search longer than remaining?
    emitter.instruction("b.gt __rt_sirepl_copy_byte");                          // yes → can't match

    emitter.instruction("mov x15, #0");                                         // match index
    emitter.label("__rt_sirepl_cmp");
    emitter.instruction("cmp x15, x2");                                         // compared all search chars?
    emitter.instruction("b.ge __rt_sirepl_found");                              // full match found

    emitter.instruction("add x16, x13, x15");                                   // subject position
    emitter.instruction("ldrb w17, [x5, x16]");                                 // load subject byte
    emitter.instruction("ldrb w9, [x1, x15]");                                  // load search byte (w9: x18 is reserved on Apple)
    // -- tolower both for comparison --
    emitter.instruction("cmp w17, #65");                                        // subject byte >= 'A'?
    emitter.instruction("b.lt 1f");                                             // skip if not
    emitter.instruction("cmp w17, #90");                                        // subject byte <= 'Z'?
    emitter.instruction("b.gt 1f");                                             // skip if not
    emitter.instruction("add w17, w17, #32");                                   // tolower subject byte
    emitter.raw("1:");
    emitter.instruction("cmp w9, #65");                                         // search byte >= 'A'?
    emitter.instruction("b.lt 2f");                                             // skip if not
    emitter.instruction("cmp w9, #90");                                         // search byte <= 'Z'?
    emitter.instruction("b.gt 2f");                                             // skip if not
    emitter.instruction("add w9, w9, #32");                                     // tolower search byte
    emitter.raw("2:");
    emitter.instruction("cmp w17, w9");                                         // compare lowered bytes
    emitter.instruction("b.ne __rt_sirepl_copy_byte");                          // mismatch → not a match
    emitter.instruction("add x15, x15, #1");                                    // advance match index
    emitter.instruction("b __rt_sirepl_cmp");                                   // continue matching

    emitter.label("__rt_sirepl_found");
    // -- copy replacement --
    emitter.instruction("ldp x3, x4, [sp, #16]");                               // reload replace
    emitter.instruction("mov x15, #0");                                         // replace copy index
    emitter.label("__rt_sirepl_rep");
    emitter.instruction("cmp x15, x4");                                         // all replacement bytes copied?
    emitter.instruction("b.ge __rt_sirepl_rep_done");                           // yes → advance past search
    emitter.instruction("ldrb w17, [x3, x15]");                                 // load replacement byte
    emitter.instruction("strb w17, [x12], #1");                                 // store to output, advance dest
    emitter.instruction("add x15, x15, #1");                                    // next replacement byte
    emitter.instruction("b __rt_sirepl_rep");                                   // continue
    emitter.label("__rt_sirepl_rep_done");
    emitter.instruction("ldr x9, [sp, #56]");                                   // php counts this replacement
    emitter.instruction("add x9, x9, #1");                                      // compute the address or sum
    emitter.instruction("str x9, [sp, #56]");                                   // move the value
    emitter.instruction("ldp x1, x2, [sp]");                                    // reload search length
    emitter.instruction("add x13, x13, x2");                                    // skip past matched search in subject
    emitter.instruction("b __rt_sirepl_loop");                                  // continue scanning

    emitter.label("__rt_sirepl_copy_byte");
    emitter.instruction("ldp x5, x6, [sp, #32]");                               // reload subject
    emitter.instruction("ldrb w17, [x5, x13]");                                 // load subject byte
    emitter.instruction("strb w17, [x12], #1");                                 // copy to output
    emitter.instruction("add x13, x13, #1");                                    // advance subject index
    emitter.instruction("b __rt_sirepl_loop");                                  // continue

    emitter.label("__rt_sirepl_done");
    emitter.instruction("ldr x1, [sp, #48]");                                   // result start
    emitter.instruction("sub x2, x12, x1");                                     // result length
    emitter.instruction("bl __rt_concat_publish");                              // call __rt_concat_publish
    emitter.instruction("ldr x0, [sp, #56]");                                   // the replacement count php's fourth argument asks for                              // advance the concat scratch offset only for scratch-backed results
    emitter.instruction("ldp x29, x30, [sp, #64]");                             // restore frame
    emitter.instruction("add sp, sp, #80");                                     // deallocate
    emitter.instruction("ret");                                                 // return

    // -- impossible result size: report the shared allocation-overflow fatal error --
    emitter.label("__rt_sirepl_size_overflow");
    emitter.instruction("b __rt_alloc_overflow");                               // unconditional branch keeps the fatal trampoline cross-atom safe
}

/// Emits the x86_64 Linux variant of `__rt_str_ireplace` and its inner loop labels.
/// Called from `emit_str_ireplace` when targeting Linux on x86_64.
///
/// # ABI
/// Input registers: search in rdi/rdx, replace in rsi/rcx, subject in r8/r9.
/// Output: result pointer in rax, result length in rdx.
/// Writes to the shared concat buffer and updates `_concat_off` upon completion.
///
/// # Behavior
/// Case-insensitive single-pass replacement using ASCII tolower on bytes in ['A'..'Z'].
/// Preserves all callee-saved registers (rbp, rbx, r12-r15) as required by the x86_64 SysV ABI.
/// Uses a 80-byte spill area on the stack for saved input pointers/lengths and loop bookkeeping.
/// The concat-buffer write offset is published atomically after the full result is written.
fn emit_str_ireplace_linux_x86_64(emitter: &mut Emitter) {
    emitter.blank();
    emitter.comment("--- runtime: str_ireplace ---");
    emitter.label_global("__rt_str_ireplace");
    emitter.instruction("push rbp");                                            // preserve the caller frame pointer before reserving str_ireplace() spill slots
    emitter.instruction("mov rbp, rsp");                                        // establish a stable frame base for the saved search, replacement, and subject strings
    emitter.instruction("sub rsp, 80");                                         // reserve aligned spill slots for the three input strings plus concat-buffer bookkeeping
    emitter.instruction("mov QWORD PTR [rbp - 8], rax");                        // preserve the search string pointer across the replacement loop
    emitter.instruction("mov QWORD PTR [rbp - 16], rdx");                       // preserve the search string length across the replacement loop
    emitter.instruction("mov QWORD PTR [rbp - 24], rdi");                       // preserve the replacement string pointer across the replacement loop
    emitter.instruction("mov QWORD PTR [rbp - 32], rsi");                       // preserve the replacement string length across the replacement loop
    emitter.instruction("mov QWORD PTR [rbp - 40], rcx");                       // preserve the subject string pointer across the replacement loop
    emitter.instruction("mov QWORD PTR [rbp - 48], r8");                        // preserve the subject string length across the replacement loop

    // -- reserve the bounded destination before the first store --
    emitter.instruction("mov r10, QWORD PTR [rbp - 16]");                       // reload the search-string length to decide how much expansion is possible
    emitter.instruction("mov rax, QWORD PTR [rbp - 48]");                       // an empty search never matches, so the subject length alone bounds the result
    emitter.instruction("test r10, r10");                                       // is the search string empty?
    emitter.instruction("jz __rt_sirepl_reserve_linux_x86_64");                 // skip the expansion arithmetic when the search string is empty
    emitter.instruction("xor rdx, rdx");                                        // clear the high dividend word before the unsigned division
    emitter.instruction("div r10");                                             // at most subject_len / search_len replacements can fire
    emitter.instruction("imul rax, QWORD PTR [rbp - 32]");                      // total replacement bytes the loop can ever emit
    emitter.instruction("jo __rt_sirepl_size_overflow_linux_x86_64");           // reject a wrapped size instead of reserving a too-small destination
    emitter.instruction("add rax, QWORD PTR [rbp - 48]");                       // upper bound = subject length plus all emitted replacement bytes
    emitter.instruction("jc __rt_sirepl_size_overflow_linux_x86_64");           // reject a wrapped bound instead of reserving a too-small destination
    emitter.label("__rt_sirepl_reserve_linux_x86_64");
    emitter.instruction("call __rt_concat_reserve");                            // reserve scratch or heap storage for the replaced string
    emitter.instruction("mov r11, rax");                                        // compute the destination pointer where the replaced string begins
    emitter.instruction("mov QWORD PTR [rbp - 56], r11");                       // preserve the replaced-string start pointer for the final string return pair
    // See the AArch64 counterpart: php's fourth argument is a by-reference COUNT, tallied in the
    // one free frame slot and returned in `rcx`, which the string result (`rax`/`rdx`) leaves free.
    emitter.instruction("mov QWORD PTR [rbp - 64], 0");                         // no replacement has fired yet
    emitter.instruction("mov QWORD PTR [rbp - 72], 0");                         // start scanning the subject string from byte offset zero

    emitter.label("__rt_sirepl_loop_linux_x86_64");
    emitter.instruction("mov r9, QWORD PTR [rbp - 72]");                        // reload the current subject-string byte offset before testing loop completion
    emitter.instruction("mov r8, QWORD PTR [rbp - 48]");                        // reload the subject-string length before testing loop completion
    emitter.instruction("cmp r9, r8");                                          // have we already consumed every byte of the subject string?
    emitter.instruction("jge __rt_sirepl_done_linux_x86_64");                   // stop once the current subject offset reaches the subject length
    emitter.instruction("mov r10, QWORD PTR [rbp - 16]");                       // reload the search-string length before testing whether a match can fit at the current offset
    emitter.instruction("test r10, r10");                                       // is the search string empty at the current replacement step?
    emitter.instruction("jz __rt_sirepl_copy_byte_linux_x86_64");               // copy the current subject byte verbatim when the search string is empty
    emitter.instruction("mov rcx, r8");                                         // copy the subject length before computing how many bytes remain at the current offset
    emitter.instruction("sub rcx, r9");                                         // compute the remaining subject-string bytes from the current offset to the end
    emitter.instruction("cmp r10, rcx");                                        // can the search string fit entirely inside the remaining subject tail?
    emitter.instruction("jg __rt_sirepl_copy_byte_linux_x86_64");               // copy the current subject byte verbatim when the search string is longer than the remaining tail
    emitter.instruction("xor rcx, rcx");                                        // start comparing the search string from byte index zero at the current subject offset

    emitter.label("__rt_sirepl_match_linux_x86_64");
    emitter.instruction("cmp rcx, r10");                                        // have all search-string bytes matched at the current subject offset?
    emitter.instruction("jge __rt_sirepl_found_linux_x86_64");                  // jump to replacement copying once the full search string matches
    emitter.instruction("mov rax, QWORD PTR [rbp - 40]");                       // reload the subject string pointer before loading the next candidate byte
    emitter.instruction("mov rdx, r9");                                         // copy the current subject offset before indexing into the subject string
    emitter.instruction("add rdx, rcx");                                        // compute the subject byte offset for the current search-byte comparison
    emitter.instruction("movzx eax, BYTE PTR [rax + rdx]");                     // load the candidate subject byte at the current match position
    emitter.instruction("cmp al, 65");                                          // is the candidate subject byte an uppercase ASCII letter at or above 'A'?
    emitter.instruction("jb __rt_sirepl_search_linux_x86_64");                  // skip lowercasing when the candidate subject byte is below 'A'
    emitter.instruction("cmp al, 90");                                          // is the candidate subject byte above the uppercase ASCII range?
    emitter.instruction("ja __rt_sirepl_search_linux_x86_64");                  // skip lowercasing when the candidate subject byte is above 'Z'
    emitter.instruction("add al, 32");                                          // lowercase the uppercase ASCII candidate subject byte before comparison

    emitter.label("__rt_sirepl_search_linux_x86_64");
    emitter.instruction("mov rdx, QWORD PTR [rbp - 8]");                        // reload the search string pointer before loading the next search byte
    emitter.instruction("movzx edx, BYTE PTR [rdx + rcx]");                     // load the search byte at the current match position
    emitter.instruction("cmp dl, 65");                                          // is the search byte an uppercase ASCII letter at or above 'A'?
    emitter.instruction("jb __rt_sirepl_cmp_linux_x86_64");                     // skip lowercasing when the search byte is below 'A'
    emitter.instruction("cmp dl, 90");                                          // is the search byte above the uppercase ASCII range?
    emitter.instruction("ja __rt_sirepl_cmp_linux_x86_64");                     // skip lowercasing when the search byte is above 'Z'
    emitter.instruction("add dl, 32");                                          // lowercase the uppercase ASCII search byte before comparison

    emitter.label("__rt_sirepl_cmp_linux_x86_64");
    emitter.instruction("cmp al, dl");                                          // compare the lowercased subject and search bytes at the current match position
    emitter.instruction("jne __rt_sirepl_copy_byte_linux_x86_64");              // copy the current subject byte verbatim on the first mismatching search byte
    emitter.instruction("add rcx, 1");                                          // advance to the next search-byte comparison after a successful byte match
    emitter.instruction("jmp __rt_sirepl_match_linux_x86_64");                  // continue matching the remaining search bytes at the current subject offset

    emitter.label("__rt_sirepl_found_linux_x86_64");
    emitter.instruction("mov rcx, QWORD PTR [rbp - 32]");                       // reload the replacement-string length before copying the replacement bytes
    emitter.instruction("xor r8d, r8d");                                        // start copying the replacement string from byte index zero

    emitter.label("__rt_sirepl_rep_linux_x86_64");
    emitter.instruction("cmp r8, rcx");                                         // have all replacement-string bytes been copied into the concat buffer?
    emitter.instruction("jge __rt_sirepl_rep_done_linux_x86_64");               // advance the subject cursor once the full replacement string has been emitted
    emitter.instruction("mov rax, QWORD PTR [rbp - 24]");                       // reload the replacement string pointer before loading the next replacement byte
    emitter.instruction("mov dl, BYTE PTR [rax + r8]");                         // load the current replacement byte
    emitter.instruction("mov BYTE PTR [r11], dl");                              // store the current replacement byte into the concat-buffer destination
    emitter.instruction("add r11, 1");                                          // advance the concat-buffer destination after storing one replacement byte
    emitter.instruction("add r8, 1");                                           // advance to the next replacement byte after a successful copy
    emitter.instruction("jmp __rt_sirepl_rep_linux_x86_64");                    // continue copying replacement bytes until the full replacement string is emitted

    emitter.label("__rt_sirepl_rep_done_linux_x86_64");
    emitter.instruction("inc QWORD PTR [rbp - 64]");                            // php counts this replacement
    emitter.instruction("mov r9, QWORD PTR [rbp - 72]");                        // reload the current subject offset before skipping the matched search string
    emitter.instruction("add r9, QWORD PTR [rbp - 16]");                        // skip past the fully matched search string inside the subject string
    emitter.instruction("mov QWORD PTR [rbp - 72], r9");                        // preserve the updated subject offset for the next replacement-loop iteration
    emitter.instruction("jmp __rt_sirepl_loop_linux_x86_64");                   // continue scanning the subject string after emitting the replacement bytes

    emitter.label("__rt_sirepl_copy_byte_linux_x86_64");
    emitter.instruction("mov rax, QWORD PTR [rbp - 40]");                       // reload the subject string pointer before copying the current unmatched subject byte
    emitter.instruction("mov r9, QWORD PTR [rbp - 72]");                        // reload the current subject offset before copying the unmatched subject byte
    emitter.instruction("mov dl, BYTE PTR [rax + r9]");                         // load the current unmatched subject byte
    emitter.instruction("mov BYTE PTR [r11], dl");                              // copy the unmatched subject byte into the concat-buffer destination
    emitter.instruction("add r11, 1");                                          // advance the concat-buffer destination after copying one unmatched subject byte
    emitter.instruction("add r9, 1");                                           // advance the subject offset by one after copying the unmatched subject byte
    emitter.instruction("mov QWORD PTR [rbp - 72], r9");                        // preserve the updated subject offset for the next replacement-loop iteration
    emitter.instruction("jmp __rt_sirepl_loop_linux_x86_64");                   // continue scanning the subject string after copying the unmatched byte

    emitter.label("__rt_sirepl_done_linux_x86_64");
    emitter.instruction("mov rax, QWORD PTR [rbp - 56]");                       // return the reserved start pointer of the replaced string in the primary x86_64 string result register
    emitter.instruction("mov rdx, r11");                                        // copy the destination end pointer so the final replaced-string length can be derived
    emitter.instruction("sub rdx, rax");                                        // derive the replaced-string length from the destination start/end pointers
    emitter.instruction("call __rt_concat_publish");                            // call __rt_concat_publish
    emitter.instruction("mov rcx, QWORD PTR [rbp - 64]");                       // the replacement count php's fourth argument asks for                            // advance the concat scratch offset only for scratch-backed results
    emitter.instruction("add rsp, 80");                                         // release the str_ireplace() spill slots before returning the replaced string
    emitter.instruction("pop rbp");                                             // restore the caller frame pointer before returning to the caller
    emitter.instruction("ret");                                                 // return the replaced string in the standard x86_64 string result registers

    // -- impossible result size: report the shared allocation-overflow fatal error --
    emitter.label("__rt_sirepl_size_overflow_linux_x86_64");
    emitter.instruction("jmp __rt_alloc_overflow");                             // unconditional branch keeps the fatal trampoline reachable from every caller
}
