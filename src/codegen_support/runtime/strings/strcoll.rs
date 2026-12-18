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
use elephc_memoir::interop::c_strings::CStringPairFrame;

const COLLATION_OPERANDS: CStringPairFrame = CStringPairFrame::new(0, 32);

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
    COLLATION_OPERANDS.emit_stage(e, p);
    e.bl_c("strcoll");                                                          // collate under the active LC_COLLATE
    e.instruction("sxtw x0, w0");                                               // strcoll returns a C int
    e.instruction("str x0, [sp, #40]");                                         // keep the result across the release
    COLLATION_OPERANDS.emit_release(e);
    e.instruction("ldr x0, [sp, #40]");                                         // the collation result
    e.instruction("ldp x29, x30, [sp, #48]");                                   // restore the frame pointer and return address
    e.instruction("add sp, sp, #64");                                           // release the frame
    e.instruction("ret");                                                       // return to the caller
}

/// Emits the x86_64 SysV `__rt_strcoll` helper.
fn emit_strcoll_linux_x86_64(e: &mut Emitter) {
    let p = "__rt_strcoll";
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
    COLLATION_OPERANDS.emit_stage(e, p);
    e.bl_c("strcoll");                                                          // collate under the active LC_COLLATE
    e.instruction("movsxd rax, eax");                                           // strcoll returns a C int
    e.instruction("mov QWORD PTR [rbp - 48], rax");                             // keep the result across the release
    COLLATION_OPERANDS.emit_release(e);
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
        for name in ["macos-aarch64", "ios-arm64", "ios-sim-arm64", "linux-aarch64", "linux-x86_64"] {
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
