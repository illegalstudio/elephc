//! Purpose:
//! Emits `__rt_obj_compare_string`, the conversion PHP applies to an object operand
//! compared with a string: the class's `__toString()` result, or a miss.
//!
//! Called from:
//! - `__rt_mixed_loose_eq` and `__rt_php_compare`, for an object beside a string.
//!
//! Key details:
//! - A class without `__toString()` is a miss, never PHP's string-conversion `Error`:
//!   such an object is unequal to, and greater than, every string.
//! - The probe order mirrors `__rt_sprintf_mixed_to_string`, which performs the call:
//!   eval-declared classes first (they may keep a compiled parent's class id), then the
//!   dense `_class_tostring_ptrs` table.
//! - The method runs arbitrary PHP and may throw; the exception unwinds through the
//!   caller's comparison frame, so callers must hold no unguarded owner across the call.
//! - The returned string is owned by the caller, who releases it with `__rt_heap_free_safe`.

use crate::codegen_support::{abi, emit::Emitter, platform::Arch};

/// Emits `__rt_obj_compare_string` for the active target.
///
/// Input: the borrowed raw object in AArch64 `x0` / x86_64 `rdi`. Output: AArch64 `x0` = 1
/// with the owned string in `x1`/`x2`, x86_64 `rax` = 1 with it in `rdi`/`rdx` (the
/// `__rt_mixed_unbox` triple registers, 1 being the string tag), or 0 without a conversion.
pub fn emit_obj_compare_string(emitter: &mut Emitter, eval_bridge: bool) {
    emitter.blank();
    emitter.comment("--- runtime: obj_compare_string ---");
    emitter.label_global("__rt_obj_compare_string");
    match emitter.target.arch {
        Arch::AArch64 => emit_aarch64(emitter, eval_bridge),
        Arch::X86_64 => emit_x86_64(emitter, eval_bridge),
    }
}

/// Emits the AArch64 body. Frame (32 bytes): `[sp,#0]` object, `[sp,#16]` saved `x29`/`x30`.
fn emit_aarch64(emitter: &mut Emitter, eval_bridge: bool) {
    // -- set up the conversion frame and keep the object --
    emitter.instruction("sub sp, sp, #32");                                     // reserve the object slot and frame linkage
    emitter.instruction("stp x29, x30, [sp, #16]");                             // save frame pointer and return address
    emitter.instruction("add x29, sp, #16");                                    // establish the conversion frame pointer
    emitter.instruction("str x0, [sp, #0]");                                    // keep the borrowed object across the probes
    emitter.instruction("cbz x0, __rt_ocs_missing");                            // a null payload has no class to convert through
    if eval_bridge {
        // -- an eval sort finishing after a throw converts nothing --
        abi::emit_load_symbol_to_reg(emitter, "x10", "_rt_compare_skip_to_string", 0);
        emitter.instruction("cbnz x10, __rt_ocs_missing");                      // a failed sort runs no more conversions
        // -- ask the eval bridge whether an eval class converts --
        abi::emit_eval_object_has_to_string(emitter, "x0");
        emitter.instruction("cbnz x0, __rt_ocs_convert");                       // an eval class supplies the conversion
        emitter.instruction("ldr x0, [sp, #0]");                                // reload the object after the bridge probe
    }
    // -- probe the native __toString() table by class id --
    emitter.instruction("ldr x11, [x0]");                                       // load the object's runtime class id
    abi::emit_load_symbol_to_reg(emitter, "x10", "_class_tostring_count", 0);
    emitter.instruction("cmp x11, x10");                                        // is the class id inside the generated table?
    emitter.instruction("b.hs __rt_ocs_missing");                               // synthetic and out-of-range ids publish no native method
    abi::emit_symbol_address(emitter, "x10", "_class_tostring_ptrs");
    emitter.instruction("ldr x10, [x10, x11, lsl #3]");                         // resolve the own or inherited __toString symbol
    emitter.instruction("cbz x10, __rt_ocs_missing");                           // a class without __toString has no string form
    // -- run __toString() and take ownership of its result --
    emitter.label("__rt_ocs_convert");
    emitter.instruction("mov x0, #6");                                          // runtime tag 6 = object
    emitter.instruction("ldr x1, [sp, #0]");                                    // borrow the receiver for the conversion
    emitter.instruction("mov x2, #0");                                          // let the eval bridge discover its own context
    emitter.instruction("bl __rt_sprintf_mixed_to_string");                     // run __toString and take an owned result in x1/x2
    emitter.instruction("mov x0, #1");                                          // report the string tag for the converted operand
    emitter.instruction("b __rt_ocs_done");                                     // return the owned string
    // -- report a miss to the caller --
    emitter.label("__rt_ocs_missing");
    emitter.instruction("mov x0, #0");                                          // report that the object has no string form
    // -- release the frame and return --
    emitter.label("__rt_ocs_done");
    emitter.instruction("ldp x29, x30, [sp, #16]");                             // restore frame pointer and return address
    emitter.instruction("add sp, sp, #32");                                     // release the conversion frame
    emitter.instruction("ret");                                                 // return the conversion result
}

/// Emits the x86_64 body. Frame (16 bytes below `rbp`): `[rbp-8]` object.
fn emit_x86_64(emitter: &mut Emitter, eval_bridge: bool) {
    // -- set up the conversion frame and keep the object --
    emitter.instruction("push rbp");                                            // save the caller frame pointer
    emitter.instruction("mov rbp, rsp");                                        // establish the conversion frame pointer
    emitter.instruction("sub rsp, 16");                                         // reserve the aligned object slot
    emitter.instruction("mov QWORD PTR [rbp - 8], rdi");                        // keep the borrowed object across the probes
    emitter.instruction("test rdi, rdi");                                       // is there an object payload at all?
    emitter.instruction("jz __rt_ocs_missing");                                 // a null payload has no class to convert through
    if eval_bridge {
        // -- an eval sort finishing after a throw converts nothing --
        abi::emit_load_symbol_to_reg(emitter, "r10", "_rt_compare_skip_to_string", 0);
        emitter.instruction("test r10, r10");                                   // is a failed sort finishing?
        emitter.instruction("jnz __rt_ocs_missing");                            // then run no more conversions
        // -- ask the eval bridge whether an eval class converts --
        abi::emit_eval_object_has_to_string(emitter, "rdi");
        emitter.instruction("test rax, rax");                                   // does an eval class supply the conversion?
        emitter.instruction("jnz __rt_ocs_convert");                            // run the eval class's own or inherited method
        emitter.instruction("mov rdi, QWORD PTR [rbp - 8]");                    // reload the object after the bridge probe
    }
    // -- probe the native __toString() table by class id --
    emitter.instruction("mov r8, QWORD PTR [rdi]");                             // load the object's runtime class id
    abi::emit_load_symbol_to_reg(emitter, "r10", "_class_tostring_count", 0);
    emitter.instruction("cmp r8, r10");                                         // is the class id inside the generated table?
    emitter.instruction("jae __rt_ocs_missing");                                // synthetic and out-of-range ids publish no native method
    abi::emit_symbol_address(emitter, "r10", "_class_tostring_ptrs");
    emitter.instruction("cmp QWORD PTR [r10 + r8 * 8], 0");                     // does the class own or inherit __toString?
    emitter.instruction("je __rt_ocs_missing");                                 // a class without __toString has no string form
    // -- run __toString() and take ownership of its result --
    emitter.label("__rt_ocs_convert");
    emitter.instruction("mov edi, 6");                                          // runtime tag 6 = object
    emitter.instruction("mov rsi, QWORD PTR [rbp - 8]");                        // borrow the receiver for the conversion
    emitter.instruction("xor edx, edx");                                        // let the eval bridge discover its own context
    emitter.instruction("call __rt_sprintf_mixed_to_string");                   // run __toString and take an owned result in rax/rdx
    emitter.instruction("mov rdi, rax");                                        // return the string pointer in the payload register
    emitter.instruction("mov eax, 1");                                          // report the string tag for the converted operand
    emitter.instruction("jmp __rt_ocs_done");                                   // return the owned string
    // -- report a miss to the caller --
    emitter.label("__rt_ocs_missing");
    emitter.instruction("xor eax, eax");                                        // report that the object has no string form
    // -- release the frame and return --
    emitter.label("__rt_ocs_done");
    emitter.instruction("leave");                                               // release the frame and restore the caller frame pointer
    emitter.instruction("ret");                                                 // return the conversion result
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::codegen_support::platform::{Platform, Target};

    /// Every target probes the class table before converting, and only bridge runtimes
    /// reference the eval probe.
    #[test]
    fn conversion_probes_before_calling_on_every_target() {
        for (platform, arch) in [
            (Platform::MacOS, Arch::AArch64),
            (Platform::Linux, Arch::AArch64),
            (Platform::Linux, Arch::X86_64),
        ] {
            for eval_bridge in [false, true] {
                let mut emitter = Emitter::new(Target::new(platform, arch));
                emit_obj_compare_string(&mut emitter, eval_bridge);
                let asm = emitter.output();
                let probe = asm.find("_class_tostring_ptrs").expect("class table probe");
                let call = asm.find("__rt_sprintf_mixed_to_string").expect("conversion call");
                assert!(probe < call, "{asm}");
                assert_eq!(
                    asm.contains("__elephc_eval_dynamic_object_has_to_string"),
                    eval_bridge,
                    "{asm}"
                );
            }
        }
    }
}
