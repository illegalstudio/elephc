//! Emits `sys_getloadavg()` for AArch64 and x86_64 Unix targets.

use crate::codegen_support::{emit::Emitter, platform::Arch};
use crate::types::PhpType;

/// Calls libc `getloadavg`, then boxes its floating-point samples or PHP `false`.
pub fn emit_sys_getloadavg(emitter: &mut Emitter) {
    emitter.blank();
    emitter.comment("--- runtime: sys_getloadavg ---");
    emitter.label_global("__rt_sys_getloadavg");
    match emitter.target.arch {
        Arch::AArch64 => emit_aarch64(emitter),
        Arch::X86_64 => emit_x86_64(emitter),
    }
}

/// Emits the AArch64 helper, retaining the boxed array while releasing its raw hash owner.
fn emit_aarch64(emitter: &mut Emitter) {
    emitter.instruction("sub sp, sp, #80");                                     // reserve load samples and aligned scratch space
    emitter.instruction("stp x29, x30, [sp, #64]");                             // preserve frame pointer and return address
    emitter.instruction("add x29, sp, #64");                                    // establish the frame pointer
    emitter.instruction("mov x0, sp");                                          // first argument points to three doubles on the stack
    emitter.instruction("mov x1, #3");                                          // request all three load averages
    emitter.bl_c("getloadavg");                                                 // libc returns the sample count or -1
    emitter.instruction("cmp w0, #0");                                          // negative return means the read failed
    emitter.instruction("b.lt __rt_sys_getloadavg_false");                      // report the libc failure as PHP false
    emitter.instruction("str w0, [sp, #24]");                                   // keep the sample count across runtime calls
    emitter.instruction("mov x0, #3");                                          // allocate room for three array entries
    emitter.instruction("mov x1, #7");                                          // hash values are mixed PHP values
    emitter.instruction("bl __rt_hash_new");                                    // create the indexed result array
    emitter.instruction("str x0, [sp, #32]");                                   // retain the current hash pointer
    emitter.instruction("str wzr, [sp, #40]");                                  // start with array index zero
    emitter.label("__rt_sys_getloadavg_loop");
    emitter.instruction("ldr w9, [sp, #40]");                                   // load the current index
    emitter.instruction("ldr w10, [sp, #24]");                                  // load the available sample count
    emitter.instruction("cmp w9, w10");                                         // stop after the samples libc returned
    emitter.instruction("b.ge __rt_sys_getloadavg_box");                        // all available averages have been inserted
    emitter.instruction("mov x10, sp");                                         // take the sample buffer's stack base
    emitter.instruction("add x10, x10, x9, lsl #3");                            // address the indexed floating-point sample
    emitter.instruction("ldr x3, [x10]");                                       // value low word holds the double's IEEE 754 bits
    emitter.instruction("mov x4, #0");                                          // floats have no high payload word
    emitter.instruction("mov x5, #2");                                          // runtime value tag 2 means float
    emitter.instruction("mov x1, x9");                                          // use the sample position as integer key
    emitter.instruction("mov x2, #-1");                                         // negative key high word marks an integer key
    emitter.instruction("ldr x0, [sp, #32]");                                   // reload the current hash pointer
    emitter.instruction("bl __rt_hash_set");                                    // append one floating-point average
    emitter.instruction("str x0, [sp, #32]");                                   // hash insertion can relocate the table
    emitter.instruction("ldr w9, [sp, #40]");                                   // recover index after the runtime call
    emitter.instruction("add w9, w9, #1");                                      // advance to the next sample
    emitter.instruction("str w9, [sp, #40]");                                   // preserve index across the next call
    emitter.instruction("b __rt_sys_getloadavg_loop");                          // continue until all returned values are inserted
    emitter.label("__rt_sys_getloadavg_box");
    emitter.instruction("ldr x1, [sp, #32]");                                   // boxed payload is the new hash pointer
    emitter.instruction("mov x2, #0");                                          // associative arrays have no high payload word
    emitter.instruction("mov x0, #5");                                          // runtime tag 5 means associative array
    emitter.instruction("bl __rt_mixed_from_value");                            // produce the PHP result cell
    emitter.instruction("str x0, [sp, #48]");                                   // keep the box while releasing the raw hash owner
    emitter.instruction("ldr x0, [sp, #32]");                                   // reload the raw hash reference
    crate::codegen_support::abi::emit_decref_if_refcounted(
        emitter,
        &PhpType::AssocArray {
            key: Box::new(PhpType::Int),
            value: Box::new(PhpType::Float),
        },
    );
    emitter.instruction("ldr x0, [sp, #48]");                                   // restore the boxed array result
    emitter.instruction("b __rt_sys_getloadavg_done");                          // leave the helper
    emitter.label("__rt_sys_getloadavg_false");
    emitter.instruction("mov x0, #3");                                          // runtime tag 3 means boolean
    emitter.instruction("mov x1, #0");                                          // false has zero payload
    emitter.instruction("mov x2, #0");                                          // false has no high payload
    emitter.instruction("bl __rt_mixed_from_value");                            // box PHP false
    emitter.label("__rt_sys_getloadavg_done");
    emitter.instruction("ldp x29, x30, [sp, #64]");                             // restore the saved frame and return address
    emitter.instruction("add sp, sp, #80");                                     // release local storage
    emitter.instruction("ret");                                                 // return the boxed result
}

/// Emits the x86_64 helper with the same libc failure and array ownership behavior.
fn emit_x86_64(emitter: &mut Emitter) {
    emitter.instruction("push rbp");                                            // preserve the caller's frame pointer
    emitter.instruction("mov rbp, rsp");                                        // establish the local frame
    emitter.instruction("sub rsp, 64");                                         // reserve samples and aligned scratch space
    emitter.instruction("lea rdi, [rbp - 24]");                                 // first argument points to three doubles
    emitter.instruction("mov esi, 3");                                          // request all three load averages
    emitter.instruction("call getloadavg");                                     // libc returns the sample count or -1
    emitter.instruction("test eax, eax");                                       // negative return means the read failed
    emitter.instruction("js __rt_sys_getloadavg_false_x86");                    // report libc failure as PHP false
    emitter.instruction("mov DWORD PTR [rbp - 40], eax");                       // retain the available sample count
    emitter.instruction("mov rdi, 3");                                          // allocate room for three array entries
    emitter.instruction("mov rsi, 7");                                          // hash values are mixed PHP values
    emitter.instruction("call __rt_hash_new");                                  // create the indexed result array
    emitter.instruction("mov QWORD PTR [rbp - 32], rax");                       // retain the current hash pointer
    emitter.instruction("mov DWORD PTR [rbp - 48], 0");                         // start with array index zero
    emitter.label("__rt_sys_getloadavg_loop_x86");
    emitter.instruction("mov eax, DWORD PTR [rbp - 48]");                       // load the current index
    emitter.instruction("cmp eax, DWORD PTR [rbp - 40]");                       // stop after the samples libc returned
    emitter.instruction("jge __rt_sys_getloadavg_box_x86");                     // all available averages have been inserted
    emitter.instruction("mov rcx, QWORD PTR [rbp + rax*8 - 24]");               // value low word holds the double's IEEE 754 bits
    emitter.instruction("mov r8, 0");                                           // floats have no high payload word
    emitter.instruction("mov r9, 2");                                           // runtime value tag 2 means float
    emitter.instruction("mov rsi, rax");                                        // use the sample position as integer key
    emitter.instruction("mov rdx, -1");                                         // negative key high word marks an integer key
    emitter.instruction("mov rdi, QWORD PTR [rbp - 32]");                       // reload the current hash pointer
    emitter.instruction("call __rt_hash_set");                                  // append one floating-point average
    emitter.instruction("mov QWORD PTR [rbp - 32], rax");                       // hash insertion can relocate the table
    emitter.instruction("add DWORD PTR [rbp - 48], 1");                         // advance to the next sample
    emitter.instruction("jmp __rt_sys_getloadavg_loop_x86");                    // continue until all returned values are inserted
    emitter.label("__rt_sys_getloadavg_box_x86");
    emitter.instruction("mov rdi, QWORD PTR [rbp - 32]");                       // boxed payload is the new hash pointer
    emitter.instruction("mov rsi, 0");                                          // associative arrays have no high payload word
    emitter.instruction("mov rax, 5");                                          // runtime tag 5 means associative array
    emitter.instruction("call __rt_mixed_from_value");                          // produce the PHP result cell
    emitter.instruction("mov QWORD PTR [rbp - 56], rax");                       // keep the box while releasing the raw hash owner
    emitter.instruction("mov rax, QWORD PTR [rbp - 32]");                       // reload the raw hash reference
    crate::codegen_support::abi::emit_decref_if_refcounted(
        emitter,
        &PhpType::AssocArray {
            key: Box::new(PhpType::Int),
            value: Box::new(PhpType::Float),
        },
    );
    emitter.instruction("mov rax, QWORD PTR [rbp - 56]");                       // restore the boxed array result
    emitter.instruction("jmp __rt_sys_getloadavg_done_x86");                    // leave the helper
    emitter.label("__rt_sys_getloadavg_false_x86");
    emitter.instruction("mov rax, 3");                                          // runtime tag 3 means boolean
    emitter.instruction("mov rdi, 0");                                          // false has zero payload
    emitter.instruction("mov rsi, 0");                                          // false has no high payload
    emitter.instruction("call __rt_mixed_from_value");                          // box PHP false
    emitter.label("__rt_sys_getloadavg_done_x86");
    emitter.instruction("add rsp, 64");                                         // release local storage
    emitter.instruction("pop rbp");                                             // restore the caller's frame pointer
    emitter.instruction("ret");                                                 // return the boxed result
}
