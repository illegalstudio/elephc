//! Purpose:
//! Emits the `__rt_similar_text` runtime helper for the PHP `similar_text` builtin.
//!
//! Called from:
//! - `crate::codegen_support::runtime::emitters::emit_runtime()` via
//!   `crate::codegen_support::runtime::strings`.
//!
//! Key details:
//! - AArch64 ABI: `x1`/`x2` and `x3`/`x4` = the two strings, matching byte count in `x0`.
//!   x86_64 ABI: `rdi`/`rsi` and `rdx`/`rcx`, count in `rax`. The percentage PHP also
//!   reports is derived from this count by the caller.
//! - It is php-src's `php_similar_char()`: find the first longest common substring in scan
//!   order (a later candidate replaces the best only when strictly longer), then add the
//!   result of the same search on the parts left of it and on the parts right of it. The
//!   left search is skipped when the longest substring was the first match found, as
//!   php-src does: nothing before it can match then.
//! - The helper calls itself for both sides, so its depth is bounded by the shorter string.

use crate::codegen_support::emit::Emitter;
use crate::codegen_support::platform::Arch;

/// Emits `__rt_similar_text` for the active target.
pub fn emit_similar_text(emitter: &mut Emitter) {
    if emitter.target.arch == Arch::X86_64 {
        emit_similar_text_linux_x86_64(emitter);
        return;
    }
    emit_similar_text_aarch64(emitter);
}

/// Emits the AArch64 `__rt_similar_text` helper.
///
/// Callee-saved registers: `x19`/`x20` and `x21`/`x22` = the two strings, `x23` = longest
/// match, `x24`/`x25` = its offsets, `x26` = number of times the best was replaced, `x27` =
/// running sum. Search scratch: `x9`/`x10` = offsets, `x11` = current match length, `x12` =
/// its limit, `x14`/`x15` = byte cursors.
fn emit_similar_text_aarch64(e: &mut Emitter) {
    let p = "__rt_similar_text";
    e.blank();
    e.comment("--- runtime: similar_text ---");
    e.label_global(p);
    e.instruction(&format!("cbz x2, {p}_none"));                                // an empty first string shares nothing
    e.instruction(&format!("cbz x4, {p}_none"));                                // an empty second string shares nothing
    e.instruction("sub sp, sp, #96");                                           // allocate the helper frame
    e.instruction("stp x29, x30, [sp, #80]");                                   // save the frame pointer and return address
    e.instruction("add x29, sp, #80");                                          // establish the helper frame pointer
    e.instruction("stp x19, x20, [sp]");                                        // preserve the first string's registers
    e.instruction("stp x21, x22, [sp, #16]");                                   // preserve the second string's registers
    e.instruction("stp x23, x24, [sp, #32]");                                   // preserve the best length and first offset registers
    e.instruction("stp x25, x26, [sp, #48]");                                   // preserve the second offset and counter registers
    e.instruction("str x27, [sp, #64]");                                        // preserve the sum register
    e.instruction("mov x19, x1");                                               // first string pointer
    e.instruction("mov x20, x2");                                               // first string length
    e.instruction("mov x21, x3");                                               // second string pointer
    e.instruction("mov x22, x4");                                               // second string length
    e.instruction("mov x23, #0");                                               // longest match so far
    e.instruction("mov x24, #0");                                               // its offset in the first string
    e.instruction("mov x25, #0");                                               // its offset in the second string
    e.instruction("mov x26, #0");                                               // how often the best was replaced

    // -- first longest common substring, in scan order --
    e.instruction("mov x9, #0");                                                // offset in the first string
    e.label(&format!("{p}_outer"));
    e.instruction("cmp x9, x20");                                               // was every first-string offset tried?
    e.instruction(&format!("b.hs {p}_found"));                                  // the search is complete
    e.instruction("mov x10, #0");                                               // offset in the second string
    e.label(&format!("{p}_inner"));
    e.instruction("cmp x10, x22");                                              // was every second-string offset tried?
    e.instruction(&format!("b.hs {p}_outer_next"));                             // move the first offset
    e.instruction("sub x12, x20, x9");                                          // bytes left in the first string
    e.instruction("sub x13, x22, x10");                                         // bytes left in the second string
    e.instruction("cmp x12, x13");                                              // which side ends first?
    e.instruction("csel x12, x12, x13, lo");                                    // a match cannot outrun the shorter rest
    e.instruction("add x14, x19, x9");                                          // first-string cursor
    e.instruction("add x15, x21, x10");                                         // second-string cursor
    e.instruction("mov x11, #0");                                               // current match length
    e.label(&format!("{p}_match"));
    e.instruction("cmp x11, x12");                                              // did the match reach an end?
    e.instruction(&format!("b.hs {p}_match_done"));                             // it cannot grow further
    e.instruction("ldrb w16, [x14, x11]");                                      // next first-string byte
    e.instruction("ldrb w17, [x15, x11]");                                      // next second-string byte
    e.instruction("cmp w16, w17");                                              // do they still agree?
    e.instruction(&format!("b.ne {p}_match_done"));                             // the match ends here
    e.instruction("add x11, x11, #1");                                          // extend the match
    e.instruction(&format!("b {p}_match"));                                     // compare the next pair
    e.label(&format!("{p}_match_done"));
    e.instruction("cmp x11, x23");                                              // is it strictly longer than the best?
    e.instruction(&format!("b.ls {p}_inner_next"));                             // no: keep the earlier one
    e.instruction("mov x23, x11");                                              // new best length
    e.instruction("add x26, x26, #1");                                          // count the replacement
    e.instruction("mov x24, x9");                                               // its first-string offset
    e.instruction("mov x25, x10");                                              // its second-string offset
    e.label(&format!("{p}_inner_next"));
    e.instruction("add x10, x10, #1");                                          // next second-string offset
    e.instruction(&format!("b {p}_inner"));                                     // try it
    e.label(&format!("{p}_outer_next"));
    e.instruction("add x9, x9, #1");                                            // next first-string offset
    e.instruction(&format!("b {p}_outer"));                                     // try it

    // -- add what the two sides of the match share --
    e.label(&format!("{p}_found"));
    e.instruction("mov x27, x23");                                              // the match itself counts
    e.instruction(&format!("cbz x23, {p}_done"));                               // nothing in common
    e.instruction(&format!("cbz x24, {p}_right"));                              // nothing lies left of it in the first string
    e.instruction(&format!("cbz x25, {p}_right"));                              // nothing lies left of it in the second string
    e.instruction("cmp x26, #1");                                               // was it the first match found?
    e.instruction(&format!("b.ls {p}_right"));                                  // then nothing before it can match
    e.instruction("mov x1, x19");                                               // left part of the first string
    e.instruction("mov x2, x24");                                               // its length
    e.instruction("mov x3, x21");                                               // left part of the second string
    e.instruction("mov x4, x25");                                               // its length
    e.instruction(&format!("bl {p}"));                                          // count what the left parts share
    e.instruction("add x27, x27, x0");                                          // add it
    e.label(&format!("{p}_right"));
    e.instruction("add x9, x24, x23");                                          // first-string offset after the match
    e.instruction("add x10, x25, x23");                                         // second-string offset after the match
    e.instruction("cmp x9, x20");                                               // does the first string continue?
    e.instruction(&format!("b.hs {p}_done"));                                   // no right part
    e.instruction("cmp x10, x22");                                              // does the second string continue?
    e.instruction(&format!("b.hs {p}_done"));                                   // no right part
    e.instruction("add x1, x19, x9");                                           // right part of the first string
    e.instruction("sub x2, x20, x9");                                           // its length
    e.instruction("add x3, x21, x10");                                          // right part of the second string
    e.instruction("sub x4, x22, x10");                                          // its length
    e.instruction(&format!("bl {p}"));                                          // count what the right parts share
    e.instruction("add x27, x27, x0");                                          // add it

    e.label(&format!("{p}_done"));
    e.instruction("mov x0, x27");                                               // return the sum
    e.instruction("ldp x19, x20, [sp]");                                        // restore the first string's registers
    e.instruction("ldp x21, x22, [sp, #16]");                                   // restore the second string's registers
    e.instruction("ldp x23, x24, [sp, #32]");                                   // restore the best length and first offset registers
    e.instruction("ldp x25, x26, [sp, #48]");                                   // restore the second offset and counter registers
    e.instruction("ldr x27, [sp, #64]");                                        // restore the sum register
    e.instruction("ldp x29, x30, [sp, #80]");                                   // restore the frame pointer and return address
    e.instruction("add sp, sp, #96");                                           // release the helper frame
    e.instruction("ret");                                                       // return to the caller
    e.label(&format!("{p}_none"));
    e.instruction("mov x0, #0");                                                // nothing in common
    e.instruction("ret");                                                       // return to the caller
}

/// Emits the x86_64 SysV `__rt_similar_text` helper.
///
/// Search registers: `rdi`/`rsi` and `rdx`/`rcx` = the two strings, `r8`/`r9` = offsets,
/// `r10` = current match length, `r11` = its limit, `rbx`/`r12` = byte cursors. The best
/// match, its offsets, the replacement counter and the running sum live in the frame, where
/// they also survive the two self-calls.
fn emit_similar_text_linux_x86_64(e: &mut Emitter) {
    let p = "__rt_similar_text";
    let x = "_linux_x86_64";
    e.blank();
    e.comment("--- runtime: similar_text ---");
    e.label_global(p);
    e.instruction("test rsi, rsi");                                             // an empty first string shares nothing
    e.instruction(&format!("jz {p}_none{x}"));                                  // return zero
    e.instruction("test rcx, rcx");                                             // an empty second string shares nothing
    e.instruction(&format!("jz {p}_none{x}"));                                  // return zero
    e.instruction("push rbp");                                                  // preserve the caller frame pointer
    e.instruction("mov rbp, rsp");                                              // establish the helper frame
    e.instruction("push rbx");                                                  // preserve the first cursor's register
    e.instruction("push r12");                                                  // preserve the second cursor's register
    e.instruction("sub rsp, 80");                                               // reserve aligned spill slots
    e.instruction("mov QWORD PTR [rbp - 24], rdi");                             // first string pointer
    e.instruction("mov QWORD PTR [rbp - 32], rsi");                             // first string length
    e.instruction("mov QWORD PTR [rbp - 40], rdx");                             // second string pointer
    e.instruction("mov QWORD PTR [rbp - 48], rcx");                             // second string length
    e.instruction("mov QWORD PTR [rbp - 56], 0");                               // longest match so far
    e.instruction("mov QWORD PTR [rbp - 64], 0");                               // its offset in the first string
    e.instruction("mov QWORD PTR [rbp - 72], 0");                               // its offset in the second string
    e.instruction("mov QWORD PTR [rbp - 80], 0");                               // how often the best was replaced

    // -- first longest common substring, in scan order --
    e.instruction("xor r8d, r8d");                                              // offset in the first string
    e.label(&format!("{p}_outer{x}"));
    e.instruction("cmp r8, rsi");                                               // was every first-string offset tried?
    e.instruction(&format!("jae {p}_found{x}"));                                // the search is complete
    e.instruction("xor r9d, r9d");                                              // offset in the second string
    e.label(&format!("{p}_inner{x}"));
    e.instruction("cmp r9, rcx");                                               // was every second-string offset tried?
    e.instruction(&format!("jae {p}_outer_next{x}"));                           // move the first offset
    e.instruction("mov r11, rsi");                                              // copy the first length
    e.instruction("sub r11, r8");                                               // bytes left in the first string
    e.instruction("mov rax, rcx");                                              // copy the second length
    e.instruction("sub rax, r9");                                               // bytes left in the second string
    e.instruction("cmp r11, rax");                                              // which side ends first?
    e.instruction("cmova r11, rax");                                            // a match cannot outrun the shorter rest
    e.instruction("lea rbx, [rdi + r8]");                                       // first-string cursor
    e.instruction("lea r12, [rdx + r9]");                                       // second-string cursor
    e.instruction("xor r10d, r10d");                                            // current match length
    e.label(&format!("{p}_match{x}"));
    e.instruction("cmp r10, r11");                                              // did the match reach an end?
    e.instruction(&format!("jae {p}_match_done{x}"));                           // it cannot grow further
    e.instruction("movzx eax, BYTE PTR [rbx + r10]");                           // next first-string byte
    e.instruction("cmp al, BYTE PTR [r12 + r10]");                              // does the second string agree?
    e.instruction(&format!("jne {p}_match_done{x}"));                           // the match ends here
    e.instruction("add r10, 1");                                                // extend the match
    e.instruction(&format!("jmp {p}_match{x}"));                                // compare the next pair
    e.label(&format!("{p}_match_done{x}"));
    e.instruction("cmp r10, QWORD PTR [rbp - 56]");                             // is it strictly longer than the best?
    e.instruction(&format!("jbe {p}_inner_next{x}"));                           // no: keep the earlier one
    e.instruction("mov QWORD PTR [rbp - 56], r10");                             // new best length
    e.instruction("add QWORD PTR [rbp - 80], 1");                               // count the replacement
    e.instruction("mov QWORD PTR [rbp - 64], r8");                              // its first-string offset
    e.instruction("mov QWORD PTR [rbp - 72], r9");                              // its second-string offset
    e.label(&format!("{p}_inner_next{x}"));
    e.instruction("add r9, 1");                                                 // next second-string offset
    e.instruction(&format!("jmp {p}_inner{x}"));                                // try it
    e.label(&format!("{p}_outer_next{x}"));
    e.instruction("add r8, 1");                                                 // next first-string offset
    e.instruction(&format!("jmp {p}_outer{x}"));                                // try it

    // -- add what the two sides of the match share --
    e.label(&format!("{p}_found{x}"));
    e.instruction("mov rax, QWORD PTR [rbp - 56]");                             // the match itself counts
    e.instruction("mov QWORD PTR [rbp - 88], rax");                             // it opens the sum
    e.instruction("test rax, rax");                                             // was anything in common?
    e.instruction(&format!("jz {p}_done{x}"));                                  // no: return zero
    e.instruction("cmp QWORD PTR [rbp - 64], 0");                               // does anything lie left of it in the first string?
    e.instruction(&format!("je {p}_right{x}"));                                 // no left part
    e.instruction("cmp QWORD PTR [rbp - 72], 0");                               // does anything lie left of it in the second string?
    e.instruction(&format!("je {p}_right{x}"));                                 // no left part
    e.instruction("cmp QWORD PTR [rbp - 80], 1");                               // was it the first match found?
    e.instruction(&format!("jbe {p}_right{x}"));                                // then nothing before it can match
    e.instruction("mov rdi, QWORD PTR [rbp - 24]");                             // left part of the first string
    e.instruction("mov rsi, QWORD PTR [rbp - 64]");                             // its length
    e.instruction("mov rdx, QWORD PTR [rbp - 40]");                             // left part of the second string
    e.instruction("mov rcx, QWORD PTR [rbp - 72]");                             // its length
    e.instruction(&format!("call {p}"));                                        // count what the left parts share
    e.instruction("add QWORD PTR [rbp - 88], rax");                             // add it
    e.label(&format!("{p}_right{x}"));
    e.instruction("mov r8, QWORD PTR [rbp - 64]");                              // first-string offset of the match
    e.instruction("add r8, QWORD PTR [rbp - 56]");                              // offset after the match
    e.instruction("mov r9, QWORD PTR [rbp - 72]");                              // second-string offset of the match
    e.instruction("add r9, QWORD PTR [rbp - 56]");                              // offset after the match
    e.instruction("cmp r8, QWORD PTR [rbp - 32]");                              // does the first string continue?
    e.instruction(&format!("jae {p}_done{x}"));                                 // no right part
    e.instruction("cmp r9, QWORD PTR [rbp - 48]");                              // does the second string continue?
    e.instruction(&format!("jae {p}_done{x}"));                                 // no right part
    e.instruction("mov rdi, QWORD PTR [rbp - 24]");                             // first string pointer
    e.instruction("add rdi, r8");                                               // right part of the first string
    e.instruction("mov rsi, QWORD PTR [rbp - 32]");                             // first string length
    e.instruction("sub rsi, r8");                                               // length of its right part
    e.instruction("mov rdx, QWORD PTR [rbp - 40]");                             // second string pointer
    e.instruction("add rdx, r9");                                               // right part of the second string
    e.instruction("mov rcx, QWORD PTR [rbp - 48]");                             // second string length
    e.instruction("sub rcx, r9");                                               // length of its right part
    e.instruction(&format!("call {p}"));                                        // count what the right parts share
    e.instruction("add QWORD PTR [rbp - 88], rax");                             // add it

    e.label(&format!("{p}_done{x}"));
    e.instruction("mov rax, QWORD PTR [rbp - 88]");                             // return the sum
    e.instruction("add rsp, 80");                                               // release the spill slots
    e.instruction("pop r12");                                                   // restore the second cursor's register
    e.instruction("pop rbx");                                                   // restore the first cursor's register
    e.instruction("pop rbp");                                                   // restore the caller frame pointer
    e.instruction("ret");                                                       // return to the caller
    e.label(&format!("{p}_none{x}"));
    e.instruction("xor eax, eax");                                              // nothing in common
    e.instruction("ret");                                                       // return to the caller
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::codegen_support::platform::Target;

    /// Verifies both targets emit the two self-calls for the left and right parts.
    #[test]
    fn similar_text_is_emitted_on_all_targets() {
        for name in ["macos-aarch64", "linux-x86_64"] {
            let target = Target::parse(name).expect("supported target");
            let mut emitter = Emitter::new(target);
            emit_similar_text(&mut emitter);
            let assembly = emitter.output();
            let call = if name == "linux-x86_64" { " call __rt_similar_text\n" } else { " bl __rt_similar_text\n" };
            assert_eq!(assembly.matches(call).count(), 2, "{name}: {assembly}");
        }
    }
}
