//! Purpose:
//! Emits the `__rt_strcoll` runtime helper for the PHP `strcoll` builtin.
//!
//! Called from:
//! - `crate::codegen_support::runtime::emitters::emit_runtime()` via
//!   `crate::codegen_support::runtime::strings`.
//!
//! Key details:
//! - AArch64 ABI: `x1`/`x2` and `x3`/`x4` = the two strings, result in `x0`.
//!   x86_64 ABI: `rdi`/`rsi` and `rdx`/`rcx`, result in `rax`.
//! - PHP returns what libc's `strcoll` returns under the active `LC_COLLATE`, which
//!   `setlocale()` can change, so the helper calls libc instead of comparing bytes.
//! - libc reads C strings: both operands are staged as NUL-terminated copies in one heap
//!   block that is freed before returning. A NUL byte inside an operand ends it there, as
//!   it does in PHP.
//! - `strcoll` returns a C `int`, which is sign-extended to the 64-bit PHP integer.

use crate::codegen_support::emit::Emitter;
use crate::codegen_support::platform::Arch;

/// Emits `__rt_strcoll` for the active target.
pub fn emit_strcoll(emitter: &mut Emitter) {
    if emitter.target.arch == Arch::X86_64 {
        emit_strcoll_linux_x86_64(emitter);
        return;
    }
    emit_strcoll_aarch64(emitter);
}

/// Emits the AArch64 `__rt_strcoll` helper.
fn emit_strcoll_aarch64(e: &mut Emitter) {
    let p = "__rt_strcoll";
    e.blank();
    e.comment("--- runtime: strcoll ---");
    e.label_global(p);
    e.instruction("sub sp, sp, #64");                                           // allocate the helper frame
    e.instruction("stp x29, x30, [sp, #48]");                                   // save the frame pointer and return address
    e.instruction("add x29, sp, #48");                                          // establish the helper frame pointer
    e.instruction("stp x1, x2, [sp]");                                          // save the first string
    e.instruction("stp x3, x4, [sp, #16]");                                     // save the second string
    e.instruction("add x0, x2, x4");                                            // bytes of both strings
    e.instruction("add x0, x0, #2");                                            // plus one NUL each
    e.instruction("bl __rt_heap_alloc");                                        // one block holds both C strings
    e.instruction("str x0, [sp, #32]");                                         // keep the block for the release
    e.instruction("ldp x1, x2, [sp]");                                          // reload the first string
    e.instruction("mov x9, #0");                                                // copy index
    e.label(&format!("{p}_first"));
    e.instruction("cmp x9, x2");                                                // was the first string copied?
    e.instruction(&format!("b.hs {p}_first_done"));                             // yes
    e.instruction("ldrb w10, [x1, x9]");                                        // load a byte
    e.instruction("strb w10, [x0, x9]");                                        // store it
    e.instruction("add x9, x9, #1");                                            // next byte
    e.instruction(&format!("b {p}_first"));                                     // keep copying
    e.label(&format!("{p}_first_done"));
    e.instruction("strb wzr, [x0, x2]");                                        // terminate the first C string
    e.instruction("add x11, x0, x2");                                           // end of the first C string
    e.instruction("add x11, x11, #1");                                          // the second starts after its NUL
    e.instruction("ldp x1, x2, [sp, #16]");                                     // reload the second string
    e.instruction("mov x9, #0");                                                // copy index
    e.label(&format!("{p}_second"));
    e.instruction("cmp x9, x2");                                                // was the second string copied?
    e.instruction(&format!("b.hs {p}_second_done"));                            // yes
    e.instruction("ldrb w10, [x1, x9]");                                        // load a byte
    e.instruction("strb w10, [x11, x9]");                                       // store it
    e.instruction("add x9, x9, #1");                                            // next byte
    e.instruction(&format!("b {p}_second"));                                    // keep copying
    e.label(&format!("{p}_second_done"));
    e.instruction("strb wzr, [x11, x2]");                                       // terminate the second C string
    e.instruction("mov x1, x11");                                               // second C string
    e.bl_c("strcoll");                                                          // collate under the active LC_COLLATE
    e.instruction("sxtw x0, w0");                                               // strcoll returns a C int
    e.instruction("str x0, [sp, #40]");                                         // keep the result across the release
    e.instruction("ldr x0, [sp, #32]");                                         // the staging block
    e.instruction("bl __rt_heap_free");                                         // is released
    e.instruction("ldr x0, [sp, #40]");                                         // the collation result
    e.instruction("ldp x29, x30, [sp, #48]");                                   // restore the frame pointer and return address
    e.instruction("add sp, sp, #64");                                           // release the frame
    e.instruction("ret");                                                       // return to the caller
}

/// Emits the x86_64 SysV `__rt_strcoll` helper.
fn emit_strcoll_linux_x86_64(e: &mut Emitter) {
    let p = "__rt_strcoll";
    let x = "_linux_x86_64";
    e.blank();
    e.comment("--- runtime: strcoll ---");
    e.label_global(p);
    e.instruction("push rbp");                                                  // preserve the caller frame pointer
    e.instruction("mov rbp, rsp");                                              // establish the helper frame
    e.instruction("sub rsp, 48");                                               // reserve the helper slots
    e.instruction("mov QWORD PTR [rbp - 8], rdi");                              // save the first string
    e.instruction("mov QWORD PTR [rbp - 16], rsi");                             // and its length
    e.instruction("mov QWORD PTR [rbp - 24], rdx");                             // save the second string
    e.instruction("mov QWORD PTR [rbp - 32], rcx");                             // and its length
    e.instruction("lea rax, [rsi + rcx + 2]");                                  // bytes of both strings plus one NUL each
    e.instruction("call __rt_heap_alloc");                                      // one block holds both C strings
    e.instruction("mov QWORD PTR [rbp - 40], rax");                             // keep the block for the release
    e.instruction("mov rsi, QWORD PTR [rbp - 8]");                              // reload the first string
    e.instruction("mov rcx, QWORD PTR [rbp - 16]");                             // and its length
    e.instruction("xor r8d, r8d");                                              // copy index
    e.label(&format!("{p}_first{x}"));
    e.instruction("cmp r8, rcx");                                               // was the first string copied?
    e.instruction(&format!("jae {p}_first_done{x}"));                           // yes
    e.instruction("movzx edx, BYTE PTR [rsi + r8]");                            // load a byte
    e.instruction("mov BYTE PTR [rax + r8], dl");                               // store it
    e.instruction("add r8, 1");                                                 // next byte
    e.instruction(&format!("jmp {p}_first{x}"));                                // keep copying
    e.label(&format!("{p}_first_done{x}"));
    e.instruction("mov BYTE PTR [rax + rcx], 0");                               // terminate the first C string
    e.instruction("lea r9, [rax + rcx + 1]");                                   // the second starts after its NUL
    e.instruction("mov rsi, QWORD PTR [rbp - 24]");                             // reload the second string
    e.instruction("mov rcx, QWORD PTR [rbp - 32]");                             // and its length
    e.instruction("xor r8d, r8d");                                              // copy index
    e.label(&format!("{p}_second{x}"));
    e.instruction("cmp r8, rcx");                                               // was the second string copied?
    e.instruction(&format!("jae {p}_second_done{x}"));                          // yes
    e.instruction("movzx edx, BYTE PTR [rsi + r8]");                            // load a byte
    e.instruction("mov BYTE PTR [r9 + r8], dl");                                // store it
    e.instruction("add r8, 1");                                                 // next byte
    e.instruction(&format!("jmp {p}_second{x}"));                               // keep copying
    e.label(&format!("{p}_second_done{x}"));
    e.instruction("mov BYTE PTR [r9 + rcx], 0");                                // terminate the second C string
    e.instruction("mov rdi, rax");                                              // first C string
    e.instruction("mov rsi, r9");                                               // second C string
    e.bl_c("strcoll");                                                          // collate under the active LC_COLLATE
    e.instruction("movsxd rax, eax");                                           // strcoll returns a C int
    e.instruction("mov QWORD PTR [rbp - 48], rax");                             // keep the result across the release
    e.instruction("mov rax, QWORD PTR [rbp - 40]");                             // the staging block
    e.instruction("call __rt_heap_free");                                       // is released
    e.instruction("mov rax, QWORD PTR [rbp - 48]");                             // the collation result
    e.instruction("mov rsp, rbp");                                              // release the helper slots
    e.instruction("pop rbp");                                                   // restore the caller frame pointer
    e.instruction("ret");                                                       // return to the caller
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::codegen_support::platform::Target;

    /// Verifies both targets stage the operands, call libc and free the staging block.
    #[test]
    fn strcoll_is_emitted_on_all_targets() {
        for name in ["macos-aarch64", "linux-x86_64"] {
            let target = Target::parse(name).expect("supported target");
            let mut emitter = Emitter::new(target);
            emit_strcoll(&mut emitter);
            let assembly = emitter.output();
            let line = |wanted: &dyn Fn(&str) -> bool| assembly.lines().position(|line| wanted(line.trim()));
            let alloc = line(&|text| text.ends_with("__rt_heap_alloc")).expect("stages the operands");
            let libc = line(&|text| {
                (text.starts_with("bl ") || text.starts_with("call "))
                    && text.contains("strcoll")
                    && !text.contains("__rt_")
            })
            .expect("calls libc");
            let free = line(&|text| text.ends_with("__rt_heap_free")).expect("frees the staging block");
            assert!(alloc < libc && libc < free, "{name}: {assembly}");
        }
    }
}
