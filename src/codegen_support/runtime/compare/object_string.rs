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
//! - The receiver is retained while its method runs, because the method can drop the last
//!   other reference to it, such as a by-reference element a sort is comparing.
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

/// Emits the AArch64 body. Frame (80 bytes): `[sp,#0]` object,
/// `[sp,#16]` its guard record, `[sp,#48]` the result, `[sp,#64]` saved `x29`/`x30`.
fn emit_aarch64(emitter: &mut Emitter, eval_bridge: bool) {
    // -- set up the conversion frame and keep the object --
    emitter.instruction("sub sp, sp, #80");                                     // reserve the object slot, guard, result and frame linkage
    emitter.instruction("stp x29, x30, [sp, #64]");                             // save frame pointer and return address
    emitter.instruction("add x29, sp, #64");                                    // establish the conversion frame pointer
    emitter.instruction("str x0, [sp, #0]");                                    // keep the borrowed object across the probes
    emitter.instruction("cbz x0, __rt_ocs_missing");                            // a null payload has no class to convert through
    // -- a sort finishing after a throw converts nothing --
    abi::emit_load_symbol_to_reg(emitter, "x10", "_rt_compare_skip_to_string", 0);
    emitter.instruction("cbnz x10, __rt_ocs_missing");                          // a failed sort runs no more conversions
    if eval_bridge {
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
    // -- the method can drop the last other reference to its receiver --
    emitter.instruction("ldr x0, [sp, #0]");                                    // reload the borrowed receiver
    abi::emit_call_label(emitter, "__rt_incref");
    emitter.instruction("ldr x0, [sp, #0]");                                    // reload the retained receiver
    abi::emit_guard_owned_at_stack(emitter, "x0", "__rt_exception_release_owned", 16);
    emitter.instruction("mov x0, #6");                                          // runtime tag 6 = object
    emitter.instruction("ldr x1, [sp, #0]");                                    // borrow the receiver for the conversion
    emitter.instruction("mov x2, #0");                                          // let the eval bridge discover its own context
    emitter.instruction("bl __rt_sprintf_mixed_to_string");                     // run __toString and take an owned result in x1/x2
    // -- release the receiver and hand back the owned string --
    emitter.instruction("stp x1, x2, [sp, #48]");                               // keep the result across the release
    abi::emit_unguard_owned_at_stack(emitter, 16);
    // -- the receiver's destructor can throw, so the string needs its own guard --
    emitter.instruction("ldr x0, [sp, #48]");                                   // the owned string pointer
    abi::emit_guard_owned_at_stack(emitter, "x0", "__rt_exception_release_owned", 16);
    emitter.instruction("ldr x0, [sp, #0]");                                    // reload the retained receiver
    abi::emit_call_label(emitter, "__rt_decref_any");
    abi::emit_unguard_owned_at_stack(emitter, 16);
    emitter.instruction("ldp x1, x2, [sp, #48]");                               // restore the converted string
    emitter.instruction("mov x0, #1");                                          // report the string tag for the converted operand
    emitter.instruction("b __rt_ocs_done");                                     // return the owned string
    // -- report a miss to the caller --
    emitter.label("__rt_ocs_missing");
    emitter.instruction("mov x0, #0");                                          // report that the object has no string form
    // -- release the frame and return --
    emitter.label("__rt_ocs_done");
    // -- restore the frame and return --
    emitter.instruction("ldp x29, x30, [sp, #64]");                             // restore frame pointer and return address
    emitter.instruction("add sp, sp, #80");                                     // release the conversion frame
    emitter.instruction("ret");                                                 // return the conversion result
}

/// Emits the x86_64 body. Frame (80 bytes below `rbp`): `[rbp-8]` object,
/// `[rbp-24]` the result, and the object's guard record at `[rsp+16]`.
fn emit_x86_64(emitter: &mut Emitter, eval_bridge: bool) {
    // -- set up the conversion frame and keep the object --
    emitter.instruction("push rbp");                                            // save the caller frame pointer
    emitter.instruction("mov rbp, rsp");                                        // establish the conversion frame pointer
    emitter.instruction("sub rsp, 80");                                         // reserve the object slot, result and guard
    emitter.instruction("mov QWORD PTR [rbp - 8], rdi");                        // keep the borrowed object across the probes
    emitter.instruction("test rdi, rdi");                                       // is there an object payload at all?
    emitter.instruction("jz __rt_ocs_missing");                                 // a null payload has no class to convert through
    // -- a sort finishing after a throw converts nothing --
    abi::emit_load_symbol_to_reg(emitter, "r10", "_rt_compare_skip_to_string", 0);
    emitter.instruction("test r10, r10");                                       // is a failed sort finishing?
    emitter.instruction("jnz __rt_ocs_missing");                                // then run no more conversions
    if eval_bridge {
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
    // -- the method can drop the last other reference to its receiver --
    emitter.instruction("mov rax, QWORD PTR [rbp - 8]");                        // reload the borrowed receiver
    abi::emit_call_label(emitter, "__rt_incref");
    emitter.instruction("mov rax, QWORD PTR [rbp - 8]");                        // reload the retained receiver
    abi::emit_guard_owned_at_stack(emitter, "rax", "__rt_exception_release_owned", 16);
    emitter.instruction("mov edi, 6");                                          // runtime tag 6 = object
    emitter.instruction("mov rsi, QWORD PTR [rbp - 8]");                        // borrow the receiver for the conversion
    emitter.instruction("xor edx, edx");                                        // let the eval bridge discover its own context
    emitter.instruction("call __rt_sprintf_mixed_to_string");                   // run __toString and take an owned result in rax/rdx
    // -- release the receiver and hand back the owned string --
    emitter.instruction("mov QWORD PTR [rbp - 24], rax");                       // keep the string pointer across the release
    emitter.instruction("mov QWORD PTR [rbp - 16], rdx");                       // and its length
    abi::emit_unguard_owned_at_stack(emitter, 16);
    // -- the receiver's destructor can throw, so the string needs its own guard --
    emitter.instruction("mov rax, QWORD PTR [rbp - 24]");                       // the owned string pointer
    abi::emit_guard_owned_at_stack(emitter, "rax", "__rt_exception_release_owned", 16);
    emitter.instruction("mov rax, QWORD PTR [rbp - 8]");                        // reload the retained receiver
    abi::emit_call_label(emitter, "__rt_decref_any");
    abi::emit_unguard_owned_at_stack(emitter, 16);
    emitter.instruction("mov rdi, QWORD PTR [rbp - 24]");                       // return the string pointer in the payload register
    emitter.instruction("mov rdx, QWORD PTR [rbp - 16]");                       // restore the string length
    emitter.instruction("mov eax, 1");                                          // report the string tag for the converted operand
    emitter.instruction("jmp __rt_ocs_done");                                   // return the owned string
    // -- report a miss to the caller --
    emitter.label("__rt_ocs_missing");
    emitter.instruction("xor eax, eax");                                        // report that the object has no string form
    // -- release the frame and return --
    emitter.label("__rt_ocs_done");
    // -- restore the frame and return --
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

    /// The converted string stays guarded while the receiver is released, because a throwing
    /// destructor would otherwise leave the string with no owner.
    #[test]
    fn converted_string_is_guarded_across_the_receiver_release() {
        for (platform, arch) in [
            (Platform::MacOS, Arch::AArch64),
            (Platform::Linux, Arch::AArch64),
            (Platform::Linux, Arch::X86_64),
        ] {
            let mut emitter = Emitter::new(Target::new(platform, arch));
            emit_obj_compare_string(&mut emitter, false);
            let asm = emitter.output();
            let after = asm.split_once("__rt_sprintf_mixed_to_string").unwrap().1;
            let before_release = after.split_once("__rt_decref_any").unwrap().0;
            let released = after.split_once("__rt_decref_any").unwrap().1;
            let guard = before_release.rfind("__rt_exception_guard_owned").expect("string guard");
            assert!(before_release.find("__rt_exception_unguard_owned").unwrap() < guard, "{asm}");
            assert!(released.contains("__rt_exception_unguard_owned"), "{asm}");
        }
    }
}
