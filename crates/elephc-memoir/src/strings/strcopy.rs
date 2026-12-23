//! Purpose:
//! Copies byte strings into mutable scratch storage or independent heap storage.
//!
//! Called from:
//! - Compiler string runtime emission.
//!
//! Key details:
//! - Scratch-backed copies publish the reserved bytes after copying.
//! - Independent copies acquire fresh storage without mbstring identity metadata.

use crate::{Arch, AssemblyEmitter, TargetAbi};

/// Detaches a borrowed string into independent concat storage using the string result ABI.
pub fn emit_copy_result(emitter: &mut impl TargetAbi) {
    emitter.emit_call_label("__rt_strcopy");
}

/// Copies a caller-bounded span using the native C argument registers.
pub fn emit_copy_bytes(emitter: &mut impl TargetAbi) {
    emitter.bl_c("memcpy");
}

/// Copies staged bytes to a staged destination after its existing prefix.
///
/// The offsets use sp on AArch64 and positive rbp displacements on x86_64.
pub fn emit_copy_after_prefix(
    emitter: &mut impl crate::Emitter, destination: usize, source: usize, length: usize, prefix: usize,
) {
    match emitter.arch() {
        Arch::AArch64 => {
            emitter.instruction(&format!("ldr x0, [sp, #{destination}]"));      // recover the result's base pointer
            emitter.instruction(&format!("add x0, x0, #{prefix}"));             // address the bytes after its already written prefix
            emitter.instruction(&format!("ldr x1, [sp, #{source}]"));           // pass the borrowed source pointer
            emitter.instruction(&format!("ldr x2, [sp, #{length}]"));           // pass the initialized byte count
        }
        Arch::X86_64 => {
            emitter.instruction(&format!("mov rdi, QWORD PTR [rbp - {destination}]")); // recover the result's base pointer
            emitter.instruction(&format!("add rdi, {prefix}"));                 // address the bytes after its already written prefix
            emitter.instruction(&format!("mov rsi, QWORD PTR [rbp - {source}]")); // pass the borrowed source pointer
            emitter.instruction(&format!("mov rdx, QWORD PTR [rbp - {length}]")); // pass the initialized byte count
        }
    }
    emit_copy_bytes(emitter);
}

/// Emits the `__rt_strcopy` runtime helper.
///
/// Copies a PHP byte-string into fresh mutable storage so it can be safely modified in place:
/// the concat scratch when it fits (advancing `_concat_off` past it), otherwise an owned heap
/// string.
///
/// # Input (ARM64 calling convention)
/// - `x1`: source string pointer
/// - `x2`: source string length
///
/// # Output (ARM64 calling convention)
/// - `x1`: new pointer to the copy
/// - `x2`: length (unchanged from input)
///
/// Clobbers every caller-saved register.
pub fn emit_strcopy(emitter: &mut (impl AssemblyEmitter + TargetAbi)) {
    if emitter.arch() == Arch::X86_64 {
        emit_strcopy_linux_x86_64(emitter);
        return;
    }

    emitter.blank();
    emitter.comment("--- runtime: strcopy ---");
    emitter.label_global("__rt_strcopy");

    // -- set up stack frame --
    emitter.instruction("sub sp, sp, #48");                                     // allocate slots for the source slice and destination
    emitter.instruction("stp x29, x30, [sp, #32]");                             // save frame pointer and return address
    emitter.instruction("add x29, sp, #32");                                    // establish new frame pointer
    emitter.instruction("stp x1, x2, [sp]");                                    // keep the source slice across the reservation
    emitter.instruction("str x19, [sp, #16]");                                  // preserve the destination across the libc copy

    // -- reserve the destination: scratch when it fits, an owned heap string otherwise --
    emitter.instruction("mov x0, x2");                                          // the copy needs exactly the source length
    emitter.instruction("bl __rt_concat_reserve");                              // x0 = destination with room for the copy
    emitter.instruction("mov x19, x0");                                         // keep the destination start across memcpy
    emitter.instruction("ldr x1, [sp]");                                        // reload the source pointer
    emitter.instruction("ldr x2, [sp, #8]");                                    // reload the source length
    emitter.bl_c("memcpy");                                                     // copy the whole source with the libc vectorized routine

    // -- publish the scratch offset and return the new pointer --
    emitter.instruction("mov x1, x19");                                         // return new pointer (start of copy)
    emitter.instruction("ldr x2, [sp, #8]");                                    // restore the copy length
    emitter.instruction("bl __rt_concat_publish");                              // advance _concat_off past a scratch-backed copy (x1/x2 preserved)

    // -- restore frame and return --
    emitter.instruction("ldr x19, [sp, #16]");                                  // restore the destination register
    emitter.instruction("ldp x29, x30, [sp, #32]");                             // restore frame pointer and return address
    emitter.instruction("add sp, sp, #48");                                     // deallocate stack frame
    emitter.instruction("ret");                                                 // return to caller
}

/// Emits the x86_64 Linux variant of `__rt_strcopy`.
///
/// Identical behavior to the ARM64 path but uses x86_64 System V ABI registers:
/// - `rax`: source string pointer (input) / copy pointer (output)
/// - `rdx`: source string length (input, preserved as return value)
///
/// Clobbers every caller-saved register.
fn emit_strcopy_linux_x86_64(emitter: &mut (impl AssemblyEmitter + TargetAbi)) {
    emitter.blank();
    emitter.comment("--- runtime: strcopy ---");
    emitter.label_global("__rt_strcopy");

    emitter.instruction("push rbp");                                            // preserve the caller frame pointer and realign the stack
    emitter.instruction("mov rbp, rsp");                                        // establish the strcopy frame
    emitter.instruction("sub rsp, 32");                                         // reserve aligned slots for the source slice and destination
    emitter.instruction("mov QWORD PTR [rbp - 8], rax");                        // keep the source pointer across the reservation
    emitter.instruction("mov QWORD PTR [rbp - 16], rdx");                       // keep the source length across the reservation

    // -- reserve the destination: scratch when it fits, an owned heap string otherwise --
    emitter.instruction("mov rax, rdx");                                        // the copy needs exactly the source length
    emitter.instruction("call __rt_concat_reserve");                            // rax = destination with room for the copy
    emitter.instruction("mov QWORD PTR [rbp - 24], rax");                       // keep the destination start across memcpy
    emitter.instruction("mov rdi, rax");                                        // first memcpy argument = destination
    emitter.instruction("mov rsi, QWORD PTR [rbp - 8]");                        // second memcpy argument = source pointer
    emitter.instruction("mov rdx, QWORD PTR [rbp - 16]");                       // third memcpy argument = source length
    emitter.bl_c("memcpy");                                                     // copy the whole source with the libc vectorized routine

    // -- publish the scratch offset and return the new pointer --
    emitter.instruction("mov rax, QWORD PTR [rbp - 24]");                       // return the start of the copy
    emitter.instruction("mov rdx, QWORD PTR [rbp - 16]");                       // return the original string length
    emitter.instruction("call __rt_concat_publish");                            // advance _concat_off past a scratch-backed copy (rax/rdx preserved)
    emitter.instruction("add rsp, 32");                                         // release the source slots
    emitter.instruction("pop rbp");                                             // restore the caller frame pointer
    emitter.instruction("ret");                                                 // return the copied string in the standard x86_64 string result registers
}

/// Emits `__rt_str_dup_owned`, which always copies a borrowed slice into a fresh owned string.
///
/// AArch64 input: `x1`/`x2` = source pointer/length; output is the same pair.
/// x86_64 input: `rax`/`rdx` = source pointer/length; output is the same pair.
/// The result is an ordinary owned string with no mbstring logical-identity metadata.
pub fn emit_str_dup_owned(emitter: &mut (impl AssemblyEmitter + TargetAbi)) {
    if emitter.arch() == Arch::X86_64 {
        emitter.blank();
        emitter.comment("--- runtime: str_dup_owned ---");
        emitter.label_global("__rt_str_dup_owned");
        emitter.instruction("push rbp");                                        // preserve the caller frame pointer across allocation
        emitter.instruction("mov rbp, rsp");                                    // establish a stable copy frame
        emitter.instruction("sub rsp, 32");                                     // reserve the source pair and destination
        emitter.instruction("mov QWORD PTR [rbp - 8], rax");                    // save the borrowed source pointer
        emitter.instruction("mov QWORD PTR [rbp - 16], rdx");                   // save the borrowed source length
        emitter.instruction("mov rax, rdx");                                    // request exactly the source byte count
        emitter.instruction("call __rt_str_new_owned");                         // allocate one owned untracked string
        emitter.instruction("mov QWORD PTR [rbp - 24], rax");                   // keep the destination across memcpy
        emitter.instruction("mov rdi, rax");                                    // first memcpy argument = destination
        emitter.instruction("mov rsi, QWORD PTR [rbp - 8]");                    // second memcpy argument = source pointer
        emitter.instruction("mov rdx, QWORD PTR [rbp - 16]");                   // third memcpy argument = source length
        emitter.bl_c("memcpy");                                                // copy the borrowed bytes with the libc vectorized routine
        emitter.instruction("mov rax, QWORD PTR [rbp - 24]");                   // return the owned destination pointer
        emitter.instruction("mov rdx, QWORD PTR [rbp - 16]");                   // return the unchanged logical length
        emitter.instruction("leave");                                           // restore the caller frame pointer
        emitter.instruction("ret");                                             // transfer the owned copy to the caller
        return;
    }
    emitter.blank();
    emitter.comment("--- runtime: str_dup_owned ---");
    emitter.label_global("__rt_str_dup_owned");
    emitter.instruction("sub sp, sp, #48");                                     // reserve the source pair, destination, and linkage
    emitter.instruction("stp x29, x30, [sp, #32]");                             // preserve the caller frame and return address
    emitter.instruction("add x29, sp, #32");                                    // establish a stable copy frame
    emitter.instruction("stp x1, x2, [sp, #0]");                                // save the borrowed source pointer and length
    emitter.instruction("mov x0, x2");                                          // request exactly the source byte count
    emitter.instruction("bl __rt_str_new_owned");                               // allocate one owned untracked string
    emitter.instruction("str x0, [sp, #16]");                                   // keep the destination across memcpy
    emitter.instruction("ldr x1, [sp, #0]");                                    // pass the borrowed source pointer
    emitter.instruction("ldr x2, [sp, #8]");                                    // pass the borrowed source length
    emitter.bl_c("memcpy");                                                     // copy the borrowed bytes with the libc vectorized routine
    emitter.instruction("ldr x1, [sp, #16]");                                   // return the owned destination pointer
    emitter.instruction("ldr x2, [sp, #8]");                                    // return the unchanged logical length
    emitter.instruction("ldp x29, x30, [sp, #32]");                             // restore the caller frame and return address
    emitter.instruction("add sp, sp, #48");                                     // release the copy frame
    emitter.instruction("ret");                                                 // transfer the owned copy to the caller
}

/// Slides a checked byte window toward the allocation base, preserving the base and length.
/// The forward copy is overlap-safe because the source starts at or after the destination.
/// AArch64 uses x1/x9/x10 for base/start/length, and x86_64 uses rax/r8/r10.
pub fn emit_compact_owned_window(emitter: &mut impl crate::Emitter, move_next: &str, done: &str) {
    match emitter.arch() {
        Arch::AArch64 => {
            // -- slide the kept bytes to the front of the owned buffer --
            emitter.instruction(&format!("cbz x9, {done}"));                    // a zero start position already has the bytes in place
            emitter.instruction(&format!("cbz x10, {done}"));                   // an empty window has nothing to move
            emitter.instruction("add x12, x1, x9");                             // x12 = read cursor at the first kept byte
            emitter.instruction("mov x13, x1");                                 // x13 = write cursor at the front of the buffer
            emitter.instruction("mov x14, x10");                                // x14 = number of bytes still to move
            emitter.label(move_next);
            emitter.instruction("ldrb w15, [x12], #1");                         // load the next kept byte and advance the read cursor
            emitter.instruction("strb w15, [x13], #1");                         // store it at the front and advance the write cursor
            emitter.instruction("subs x14, x14, #1");                           // one fewer byte left to move
            emitter.instruction(&format!("b.ne {move_next}"));                  // keep moving until the whole window has slid forward
        }
        Arch::X86_64 => {
            // -- slide the kept bytes to the front of the owned buffer --
            emitter.instruction("test r8, r8");                                 // is the window already at the front of the buffer?
            emitter.instruction(&format!("jz {done}"));                         // a zero start position already has the bytes in place
            emitter.instruction("test r10, r10");                               // does the window keep any bytes at all?
            emitter.instruction(&format!("jz {done}"));                         // an empty window has nothing to move
            emitter.instruction("mov rsi, rax");                                // seed the read cursor from the owned buffer base
            emitter.instruction("add rsi, r8");                                 // advance the read cursor to the first kept byte
            emitter.instruction("mov rdi, rax");                                // seed the write cursor at the front of the owned buffer
            emitter.instruction("mov rcx, r10");                                // seed the move counter from the kept byte count
            emitter.label(move_next);
            emitter.instruction("mov r11b, BYTE PTR [rsi]");                    // load the next kept byte from the read cursor
            emitter.instruction("mov BYTE PTR [rdi], r11b");                    // store it at the write cursor near the front of the buffer
            emitter.instruction("add rsi, 1");                                  // advance the read cursor past the copied byte
            emitter.instruction("add rdi, 1");                                  // advance the write cursor past the copied byte
            emitter.instruction("sub rcx, 1");                                  // one fewer byte left to move
            emitter.instruction(&format!("jnz {move_next}"));                   // keep moving until the whole window has slid forward
        }
    }
}
