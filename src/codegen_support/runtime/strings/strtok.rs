//! Purpose:
//! Emits the `__rt_strtok` runtime helper for the PHP `strtok` builtin.
//!
//! Called from:
//! - `crate::codegen_support::runtime::emitters::emit_runtime()` via
//!   `crate::codegen_support::runtime::strings`.
//!
//! Key details:
//! - AArch64 ABI: `x0` = 1 when the call supplies a new string, `x1`/`x2` = that string,
//!   `x3`/`x4` = the delimiter list. Status in `x0`, token in `x1`/`x2`.
//!   x86_64 ABI: `r8` = the flag, `rdi`/`rsi` = the string, `rdx`/`rcx` = the delimiters.
//!   Status in `rcx`, token in `rax`/`rdx`.
//! - Status 1 = a token was returned, 0 = PHP `false`, 2 = `false` because no string was
//!   ever supplied, which is the case PHP warns about; the caller raises that warning.
//! - The tokenized string lives between calls, as php-src keeps it per request: the helper
//!   owns a heap copy in `_strtok_ptr`/`_strtok_len`, the resume offset in `_strtok_pos`, and
//!   `_strtok_active` says whether a string is held. A new string releases the previous copy.
//! - As in php-src, leading delimiters are skipped, the token ends at the next delimiter and
//!   the scan resumes one byte past it; when only delimiters are left the string is forgotten,
//!   while running off the end keeps it, so later calls return `false` without a warning.
//! - The token is copied to concat scratch: the held copy can be released by the next call
//!   while an earlier token is still in use.
//! - `__rt_strtok_release` drops the held copy and clears `_strtok_active`, which is php-src's
//!   request shutdown for the tokenizer. Program exit calls it so the copy is not reported
//!   as a leak, and a web worker calls it between requests, before the arena that holds the
//!   copy is reset. It takes no arguments and returns nothing.
//! - The delimiters become a 256-bit membership bitmap in the helper's frame.

use crate::codegen_support::abi;
use crate::codegen_support::emit::Emitter;
use crate::codegen_support::platform::Arch;

/// Emits `__rt_strtok` and `__rt_strtok_release` for the active target.
pub fn emit_strtok(emitter: &mut Emitter) {
    if emitter.target.arch == Arch::X86_64 {
        emit_strtok_linux_x86_64(emitter);
        emit_strtok_release_linux_x86_64(emitter);
        return;
    }
    emit_strtok_aarch64(emitter);
    emit_strtok_release_aarch64(emitter);
}

/// Emits the AArch64 `__rt_strtok_release` helper, which forgets the held string.
fn emit_strtok_release_aarch64(e: &mut Emitter) {
    let p = "__rt_strtok_release";
    e.blank();
    e.comment("--- runtime: strtok_release ---");
    e.label_global(p);
    e.instruction("stp x29, x30, [sp, #-16]!");                                 // save the frame pointer and return address
    e.instruction("mov x29, sp");                                               // establish the helper frame pointer
    abi::emit_symbol_address(e, "x9", "_strtok_active");
    e.instruction("ldr x10, [x9]");                                             // is a string held?
    e.instruction(&format!("cbz x10, {p}_done"));                               // nothing to release
    e.instruction("str xzr, [x9]");                                             // no string is held from now on
    abi::emit_symbol_address(e, "x9", "_strtok_ptr");
    e.instruction("ldr x0, [x9]");                                              // the held copy
    e.instruction("bl __rt_heap_free_safe");                                    // release it
    e.label(&format!("{p}_done"));
    e.instruction("ldp x29, x30, [sp], #16");                                   // restore the frame pointer and return address
    e.instruction("ret");                                                       // return to the caller
}

/// Emits the x86_64 SysV `__rt_strtok_release` helper, which forgets the held string.
fn emit_strtok_release_linux_x86_64(e: &mut Emitter) {
    let p = "__rt_strtok_release";
    let x = "_linux_x86_64";
    e.blank();
    e.comment("--- runtime: strtok_release ---");
    e.label_global(p);
    e.instruction("push rbp");                                                  // preserve the caller frame pointer and align the stack
    e.instruction("mov rbp, rsp");                                              // establish the helper frame
    abi::emit_symbol_address(e, "r9", "_strtok_active");
    e.instruction("mov r10, QWORD PTR [r9]");                                   // is a string held?
    e.instruction("test r10, r10");                                             // test the flag
    e.instruction(&format!("jz {p}_done{x}"));                                  // nothing to release
    e.instruction("mov QWORD PTR [r9], 0");                                     // no string is held from now on
    abi::emit_symbol_address(e, "r9", "_strtok_ptr");
    e.instruction("mov rax, QWORD PTR [r9]");                                   // the held copy
    e.instruction("call __rt_heap_free_safe");                                  // release it
    e.label(&format!("{p}_done{x}"));
    e.instruction("pop rbp");                                                   // restore the caller frame pointer
    e.instruction("ret");                                                       // return to the caller
}

/// Emits the AArch64 `__rt_strtok` helper.
///
/// Frame: the bitmap at `[sp, #0..32)`, then the saved registers. `x19`/`x20` = delimiter
/// list while the bitmap is built, `x21`/`x22` = held string, `x23` = token start, `x24` =
/// token end.
fn emit_strtok_aarch64(e: &mut Emitter) {
    let p = "__rt_strtok";
    e.blank();
    e.comment("--- runtime: strtok ---");
    e.label_global(p);
    e.instruction("sub sp, sp, #96");                                           // allocate the bitmap and the saved registers
    e.instruction("stp x29, x30, [sp, #80]");                                   // save the frame pointer and return address
    e.instruction("add x29, sp, #80");                                          // establish the helper frame pointer
    e.instruction("stp x19, x20, [sp, #32]");                                   // preserve the delimiter registers
    e.instruction("stp x21, x22, [sp, #48]");                                   // preserve the held string registers
    e.instruction("stp x23, x24, [sp, #64]");                                   // preserve the token bound registers
    e.instruction("mov x19, x3");                                               // delimiter list pointer
    e.instruction("mov x20, x4");                                               // delimiter list length
    e.instruction(&format!("cbz x0, {p}_state"));                               // no new string: resume the held one

    // -- take a private copy of the new string and drop the previous one --
    e.instruction("bl __rt_str_persist");                                       // own a heap copy of the new string
    e.instruction("mov x21, x1");                                               // the copy's pointer
    e.instruction("mov x22, x2");                                               // its length
    abi::emit_symbol_address(e, "x9", "_strtok_active");
    e.instruction("ldr x10, [x9]");                                             // is an earlier string still held?
    e.instruction(&format!("cbz x10, {p}_store"));                              // nothing to release
    abi::emit_symbol_address(e, "x9", "_strtok_ptr");
    e.instruction("ldr x0, [x9]");                                              // the earlier copy
    e.instruction("bl __rt_heap_free_safe");                                    // release it
    e.label(&format!("{p}_store"));
    abi::emit_symbol_address(e, "x9", "_strtok_ptr");
    e.instruction("str x21, [x9]");                                             // hold the new copy
    abi::emit_symbol_address(e, "x9", "_strtok_len");
    e.instruction("str x22, [x9]");                                             // and its length
    abi::emit_symbol_address(e, "x9", "_strtok_pos");
    e.instruction("str xzr, [x9]");                                             // tokenizing starts at its first byte
    abi::emit_symbol_address(e, "x9", "_strtok_active");
    e.instruction("mov x10, #1");                                               // a string is held from now on
    e.instruction("str x10, [x9]");                                             // record it

    // -- load the tokenizer state --
    e.label(&format!("{p}_state"));
    abi::emit_symbol_address(e, "x9", "_strtok_active");
    e.instruction("ldr x10, [x9]");                                             // is a string held?
    e.instruction(&format!("cbz x10, {p}_inactive"));                           // no: the caller warns
    abi::emit_symbol_address(e, "x9", "_strtok_ptr");
    e.instruction("ldr x21, [x9]");                                             // held string pointer
    abi::emit_symbol_address(e, "x9", "_strtok_len");
    e.instruction("ldr x22, [x9]");                                             // held string length
    abi::emit_symbol_address(e, "x9", "_strtok_pos");
    e.instruction("ldr x23, [x9]");                                             // resume offset
    e.instruction("cmp x23, x22");                                              // was the end already reached?
    e.instruction(&format!("b.hs {p}_false"));                                  // then there is no token

    // -- build the delimiter bitmap --
    e.instruction("stp xzr, xzr, [sp]");                                        // clear bitmap words 0 and 1
    e.instruction("stp xzr, xzr, [sp, #16]");                                   // clear bitmap words 2 and 3
    e.instruction("mov x9, #0");                                                // delimiter index
    e.label(&format!("{p}_mask"));
    e.instruction("cmp x9, x20");                                               // was every delimiter recorded?
    e.instruction(&format!("b.hs {p}_skip"));                                   // the bitmap is complete
    e.instruction("ldrb w10, [x19, x9]");                                       // next delimiter byte
    e.instruction("lsr w11, w10, #6");                                          // its bitmap word
    e.instruction("and w12, w10, #63");                                         // its bit in that word
    e.instruction("mov x13, #1");                                               // a single-bit mask
    e.instruction("lsl x13, x13, x12");                                         // moved to the byte's position
    e.instruction("ldr x14, [sp, x11, lsl #3]");                                // load the bitmap word
    e.instruction("orr x14, x14, x13");                                         // mark the byte as a delimiter
    e.instruction("str x14, [sp, x11, lsl #3]");                                // store the bitmap word
    e.instruction("add x9, x9, #1");                                            // next delimiter
    e.instruction(&format!("b {p}_mask"));                                      // keep recording

    // -- skip leading delimiters --
    e.label(&format!("{p}_skip"));
    e.instruction("ldrb w10, [x21, x23]");                                      // byte at the candidate start
    e.instruction("lsr w11, w10, #6");                                          // its bitmap word
    e.instruction("and w12, w10, #63");                                         // its bit in that word
    e.instruction("ldr x14, [sp, x11, lsl #3]");                                // load the bitmap word
    e.instruction("lsr x14, x14, x12");                                         // bring the byte's bit to position 0
    e.instruction(&format!("tbz x14, #0, {p}_start"));                          // not a delimiter: the token starts here
    e.instruction("add x23, x23, #1");                                          // skip the delimiter
    e.instruction("cmp x23, x22");                                              // are bytes left?
    e.instruction(&format!("b.lo {p}_skip"));                                   // test the next one
    e.instruction("mov x0, x21");                                               // only delimiters were left: the held copy
    e.instruction("bl __rt_heap_free_safe");                                    // is released
    abi::emit_symbol_address(e, "x9", "_strtok_active");
    e.instruction("str xzr, [x9]");                                             // and forgotten
    e.instruction(&format!("b {p}_false"));                                     // there is no token

    // -- find the end of the token --
    e.label(&format!("{p}_start"));
    e.instruction("add x24, x23, #1");                                          // the first byte belongs to the token
    e.label(&format!("{p}_scan"));
    e.instruction("cmp x24, x22");                                              // did the token reach the end?
    e.instruction(&format!("b.hs {p}_found"));                                  // it ends there
    e.instruction("ldrb w10, [x21, x24]");                                      // next byte
    e.instruction("lsr w11, w10, #6");                                          // its bitmap word
    e.instruction("and w12, w10, #63");                                         // its bit in that word
    e.instruction("ldr x14, [sp, x11, lsl #3]");                                // load the bitmap word
    e.instruction("lsr x14, x14, x12");                                         // bring the byte's bit to position 0
    e.instruction(&format!("tbnz x14, #0, {p}_found"));                         // a delimiter ends the token
    e.instruction("add x24, x24, #1");                                          // the byte belongs to the token
    e.instruction(&format!("b {p}_scan"));                                      // keep scanning

    // -- record the resume offset and copy the token out --
    e.label(&format!("{p}_found"));
    e.instruction("add x10, x24, #1");                                          // resume one byte past the delimiter
    abi::emit_symbol_address(e, "x9", "_strtok_pos");
    e.instruction("str x10, [x9]");                                             // record the resume offset
    e.instruction("sub x0, x24, x23");                                          // token length
    e.instruction("bl __rt_concat_reserve");                                    // reserve the result
    e.instruction("mov x1, x0");                                                // result pointer
    e.instruction("sub x2, x24, x23");                                          // result length
    e.instruction("add x9, x21, x23");                                          // token source
    e.instruction("mov x10, #0");                                               // copy index
    e.label(&format!("{p}_copy"));
    e.instruction("cmp x10, x2");                                               // was every byte copied?
    e.instruction(&format!("b.hs {p}_publish"));                                // the token is complete
    e.instruction("ldrb w11, [x9, x10]");                                       // load a token byte
    e.instruction("strb w11, [x1, x10]");                                       // store it
    e.instruction("add x10, x10, #1");                                          // next byte
    e.instruction(&format!("b {p}_copy"));                                      // keep copying
    e.label(&format!("{p}_publish"));
    e.instruction("bl __rt_concat_publish");                                    // publish the token
    e.instruction("mov x0, #1");                                                // status: a token was returned
    e.instruction(&format!("b {p}_return"));                                    // restore and return

    e.label(&format!("{p}_false"));
    e.instruction("mov x0, #0");                                                // status: false
    e.instruction(&format!("b {p}_return"));                                    // restore and return
    e.label(&format!("{p}_inactive"));
    e.instruction("mov x0, #2");                                                // status: false, no string was supplied
    e.label(&format!("{p}_return"));
    e.instruction("ldp x19, x20, [sp, #32]");                                   // restore the delimiter registers
    e.instruction("ldp x21, x22, [sp, #48]");                                   // restore the held string registers
    e.instruction("ldp x23, x24, [sp, #64]");                                   // restore the token bound registers
    e.instruction("ldp x29, x30, [sp, #80]");                                   // restore the frame pointer and return address
    e.instruction("add sp, sp, #96");                                           // release the frame
    e.instruction("ret");                                                       // return to the caller
}

/// Emits the x86_64 SysV `__rt_strtok` helper.
///
/// Frame: the bitmap at `[rsp, rsp + 32)`. `rbx`/`r12` = delimiter list while the bitmap is
/// built, then `rbx` = token end; `r13`/`r14` = held string, `r15` = token start.
fn emit_strtok_linux_x86_64(e: &mut Emitter) {
    let p = "__rt_strtok";
    let x = "_linux_x86_64";
    e.blank();
    e.comment("--- runtime: strtok ---");
    e.label_global(p);
    e.instruction("push rbp");                                                  // preserve the caller frame pointer
    e.instruction("mov rbp, rsp");                                              // establish the helper frame
    e.instruction("push rbx");                                                  // preserve the delimiter pointer register
    e.instruction("push r12");                                                  // preserve the delimiter length register
    e.instruction("push r13");                                                  // preserve the held string pointer register
    e.instruction("push r14");                                                  // preserve the held string length register
    e.instruction("push r15");                                                  // preserve the token start register
    e.instruction("sub rsp, 40");                                               // reserve the aligned bitmap
    e.instruction("mov rbx, rdx");                                              // delimiter list pointer
    e.instruction("mov r12, rcx");                                              // delimiter list length
    e.instruction("test r8, r8");                                               // does the call supply a new string?
    e.instruction(&format!("jz {p}_state{x}"));                                 // no: resume the held one

    // -- take a private copy of the new string and drop the previous one --
    e.instruction("mov rax, rdi");                                              // new string pointer
    e.instruction("mov rdx, rsi");                                              // new string length
    e.instruction("call __rt_str_persist");                                     // own a heap copy of the new string
    e.instruction("mov r13, rax");                                              // the copy's pointer
    e.instruction("mov r14, rdx");                                              // its length
    abi::emit_symbol_address(e, "r9", "_strtok_active");
    e.instruction("mov r10, QWORD PTR [r9]");                                   // is an earlier string still held?
    e.instruction("test r10, r10");                                             // test the flag
    e.instruction(&format!("jz {p}_store{x}"));                                 // nothing to release
    abi::emit_symbol_address(e, "r9", "_strtok_ptr");
    e.instruction("mov rax, QWORD PTR [r9]");                                   // the earlier copy
    e.instruction("call __rt_heap_free_safe");                                  // release it
    e.label(&format!("{p}_store{x}"));
    abi::emit_symbol_address(e, "r9", "_strtok_ptr");
    e.instruction("mov QWORD PTR [r9], r13");                                   // hold the new copy
    abi::emit_symbol_address(e, "r9", "_strtok_len");
    e.instruction("mov QWORD PTR [r9], r14");                                   // and its length
    abi::emit_symbol_address(e, "r9", "_strtok_pos");
    e.instruction("mov QWORD PTR [r9], 0");                                     // tokenizing starts at its first byte
    abi::emit_symbol_address(e, "r9", "_strtok_active");
    e.instruction("mov QWORD PTR [r9], 1");                                     // a string is held from now on

    // -- load the tokenizer state --
    e.label(&format!("{p}_state{x}"));
    abi::emit_symbol_address(e, "r9", "_strtok_active");
    e.instruction("mov r10, QWORD PTR [r9]");                                   // is a string held?
    e.instruction("test r10, r10");                                             // test the flag
    e.instruction(&format!("jz {p}_inactive{x}"));                              // no: the caller warns
    abi::emit_symbol_address(e, "r9", "_strtok_ptr");
    e.instruction("mov r13, QWORD PTR [r9]");                                   // held string pointer
    abi::emit_symbol_address(e, "r9", "_strtok_len");
    e.instruction("mov r14, QWORD PTR [r9]");                                   // held string length
    abi::emit_symbol_address(e, "r9", "_strtok_pos");
    e.instruction("mov r15, QWORD PTR [r9]");                                   // resume offset
    e.instruction("cmp r15, r14");                                              // was the end already reached?
    e.instruction(&format!("jae {p}_false{x}"));                                // then there is no token

    // -- build the delimiter bitmap --
    e.instruction("mov QWORD PTR [rsp], 0");                                    // clear bitmap word 0
    e.instruction("mov QWORD PTR [rsp + 8], 0");                                // clear bitmap word 1
    e.instruction("mov QWORD PTR [rsp + 16], 0");                               // clear bitmap word 2
    e.instruction("mov QWORD PTR [rsp + 24], 0");                               // clear bitmap word 3
    e.instruction("xor r9d, r9d");                                              // delimiter index
    e.label(&format!("{p}_mask{x}"));
    e.instruction("cmp r9, r12");                                               // was every delimiter recorded?
    e.instruction(&format!("jae {p}_skip{x}"));                                 // the bitmap is complete
    e.instruction("movzx eax, BYTE PTR [rbx + r9]");                            // next delimiter byte
    e.instruction("mov ecx, eax");                                              // copy it for the bit index
    e.instruction("shr eax, 6");                                                // its bitmap word
    e.instruction("and ecx, 63");                                               // its bit in that word
    e.instruction("mov r10d, 1");                                               // a single-bit mask
    e.instruction("shl r10, cl");                                               // moved to the byte's position
    e.instruction("or QWORD PTR [rsp + rax * 8], r10");                         // mark the byte as a delimiter
    e.instruction("add r9, 1");                                                 // next delimiter
    e.instruction(&format!("jmp {p}_mask{x}"));                                 // keep recording

    // -- skip leading delimiters --
    e.label(&format!("{p}_skip{x}"));
    e.instruction("movzx eax, BYTE PTR [r13 + r15]");                           // byte at the candidate start
    e.instruction("mov ecx, eax");                                              // copy it for the bit index
    e.instruction("shr eax, 6");                                                // its bitmap word
    e.instruction("and ecx, 63");                                               // its bit in that word
    e.instruction("mov r10, QWORD PTR [rsp + rax * 8]");                        // load the bitmap word
    e.instruction("bt r10, rcx");                                               // is the byte a delimiter?
    e.instruction(&format!("jnc {p}_start{x}"));                                // no: the token starts here
    e.instruction("add r15, 1");                                                // skip the delimiter
    e.instruction("cmp r15, r14");                                              // are bytes left?
    e.instruction(&format!("jb {p}_skip{x}"));                                  // test the next one
    e.instruction("mov rax, r13");                                              // only delimiters were left: the held copy
    e.instruction("call __rt_heap_free_safe");                                  // is released
    abi::emit_symbol_address(e, "r9", "_strtok_active");
    e.instruction("mov QWORD PTR [r9], 0");                                     // and forgotten
    e.instruction(&format!("jmp {p}_false{x}"));                                // there is no token

    // -- find the end of the token --
    e.label(&format!("{p}_start{x}"));
    e.instruction("lea rbx, [r15 + 1]");                                        // the first byte belongs to the token
    e.label(&format!("{p}_scan{x}"));
    e.instruction("cmp rbx, r14");                                              // did the token reach the end?
    e.instruction(&format!("jae {p}_found{x}"));                                // it ends there
    e.instruction("movzx eax, BYTE PTR [r13 + rbx]");                           // next byte
    e.instruction("mov ecx, eax");                                              // copy it for the bit index
    e.instruction("shr eax, 6");                                                // its bitmap word
    e.instruction("and ecx, 63");                                               // its bit in that word
    e.instruction("mov r10, QWORD PTR [rsp + rax * 8]");                        // load the bitmap word
    e.instruction("bt r10, rcx");                                               // is the byte a delimiter?
    e.instruction(&format!("jc {p}_found{x}"));                                 // a delimiter ends the token
    e.instruction("add rbx, 1");                                                // the byte belongs to the token
    e.instruction(&format!("jmp {p}_scan{x}"));                                 // keep scanning

    // -- record the resume offset and copy the token out --
    e.label(&format!("{p}_found{x}"));
    e.instruction("lea r10, [rbx + 1]");                                        // resume one byte past the delimiter
    abi::emit_symbol_address(e, "r9", "_strtok_pos");
    e.instruction("mov QWORD PTR [r9], r10");                                   // record the resume offset
    e.instruction("mov rax, rbx");                                              // token end
    e.instruction("sub rax, r15");                                              // token length
    e.instruction("call __rt_concat_reserve");                                  // reserve the result
    e.instruction("lea rsi, [r13 + r15]");                                      // token source
    e.instruction("mov rdx, rbx");                                              // token end
    e.instruction("sub rdx, r15");                                              // result length
    e.instruction("xor r10d, r10d");                                            // copy index
    e.label(&format!("{p}_copy{x}"));
    e.instruction("cmp r10, rdx");                                              // was every byte copied?
    e.instruction(&format!("jae {p}_publish{x}"));                              // the token is complete
    e.instruction("movzx ecx, BYTE PTR [rsi + r10]");                           // load a token byte
    e.instruction("mov BYTE PTR [rax + r10], cl");                              // store it
    e.instruction("add r10, 1");                                                // next byte
    e.instruction(&format!("jmp {p}_copy{x}"));                                 // keep copying
    e.label(&format!("{p}_publish{x}"));
    e.instruction("call __rt_concat_publish");                                  // publish the token
    e.instruction("mov ecx, 1");                                                // status: a token was returned
    e.instruction(&format!("jmp {p}_return{x}"));                               // restore and return

    e.label(&format!("{p}_false{x}"));
    e.instruction("xor ecx, ecx");                                              // status: false
    e.instruction(&format!("jmp {p}_return{x}"));                               // restore and return
    e.label(&format!("{p}_inactive{x}"));
    e.instruction("mov ecx, 2");                                                // status: false, no string was supplied
    e.label(&format!("{p}_return{x}"));
    e.instruction("add rsp, 40");                                               // release the bitmap
    e.instruction("pop r15");                                                   // restore the token start register
    e.instruction("pop r14");                                                   // restore the held string length register
    e.instruction("pop r13");                                                   // restore the held string pointer register
    e.instruction("pop r12");                                                   // restore the delimiter length register
    e.instruction("pop rbx");                                                   // restore the delimiter pointer register
    e.instruction("pop rbp");                                                   // restore the caller frame pointer
    e.instruction("ret");                                                       // return to the caller
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::codegen_support::platform::Target;

    /// Verifies both targets hold the string in the tokenizer globals and report the three statuses.
    #[test]
    fn strtok_is_emitted_on_all_targets() {
        for name in ["macos-aarch64", "linux-x86_64"] {
            let target = Target::parse(name).expect("supported target");
            let mut emitter = Emitter::new(target);
            emit_strtok(&mut emitter);
            let assembly = emitter.output();
            for symbol in ["_strtok_ptr", "_strtok_len", "_strtok_pos", "_strtok_active"] {
                assert!(assembly.contains(symbol), "{name}: missing {symbol}");
            }
            assert!(assembly.contains("__rt_str_persist"), "{name}");
            assert!(assembly.contains("__rt_concat_publish"), "{name}");
            assert_eq!(assembly.matches("__rt_heap_free_safe").count(), 3, "{name}");
        }
    }

    /// Verifies both targets emit the shutdown helper that clears the flag and frees the copy.
    #[test]
    fn strtok_release_is_emitted_on_all_targets() {
        for name in ["macos-aarch64", "linux-x86_64"] {
            let target = Target::parse(name).expect("supported target");
            let mut emitter = Emitter::new(target);
            emit_strtok(&mut emitter);
            let assembly = emitter.output();
            let release = assembly
                .split("--- runtime: strtok_release ---")
                .nth(1)
                .unwrap_or_else(|| panic!("{name}: missing __rt_strtok_release"));
            assert!(release.contains("__rt_strtok_release"), "{name}");
            assert!(release.contains("_strtok_active"), "{name}");
            assert!(release.contains("_strtok_ptr"), "{name}");
            assert!(release.contains("__rt_heap_free_safe"), "{name}");
        }
    }
}
