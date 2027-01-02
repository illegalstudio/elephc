//! Purpose:
//! Emits `__rt_object_string_operand`, the conversion PHP applies to an object compared with
//! a string: a class with `__toString()` is converted, any other object is not comparable.
//!
//! Called from:
//! - `crate::codegen_support::runtime::emitters::emit_runtime()` via `crate::codegen_support::runtime::compare`.
//! - `__rt_mixed_loose_eq` (`==`) and `__rt_php_compare` (`<`, `>`, `<=>`).
//!
//! Key details:
//! - The conversion itself is `__rt_sprintf_mixed_to_string`, which owns native and eval method
//!   dispatch. This helper only asks first whether the class converts at all, because a missing
//!   `__toString()` is an ordinary "not comparable" here, not the string-cast `Error`.
//! - The method is user code: it may drop the last reference to its own receiver, throw, or run
//!   comparisons of its own. The receiver is retained and guarded for the call, and the outer
//!   comparison's cycle-detection state is put back afterwards.
//! - The string operand is only borrowed from storage the method can overwrite, so it is copied
//!   before the call and the comparison uses the copy.
//! - The AArch64 symbol helpers use `x9` (or `x10`) as scratch, so no value stays there across them.
//! - The caller owns both returned strings and releases them with `__rt_heap_free_safe`.

use super::stack_error::{GUARD_DEPTH_SYMBOL, GUARD_OBJECT_SYMBOL};
use crate::codegen_support::{abi, emit::Emitter, platform::Arch};

/// Exception-cleanup routine that releases one owned heap value of any kind.
const RELEASE_OWNED: &str = "__rt_exception_release_owned";

/// Emits `__rt_object_string_operand(object, other, other_len) -> (converted, ptr, len, copy)`.
///
/// AArch64 takes the raw object in `x0` and the borrowed string in `x1`/`x2`, and returns
/// `x0`/`x1`/`x2` and the copied string in `x3`. x86_64 takes `rdi` and `rsi`/`rdx`, and returns
/// `rax`/`rdi`/`rdx` and the copy in `rsi`. The copy keeps the length it was passed with.
/// `converted` is zero when the class has no `__toString()`; nothing else is returned then.
/// An exception from the method propagates.
pub fn emit_object_string_operand(emitter: &mut Emitter, eval_bridge: bool) {
    emitter.blank();
    emitter.comment("--- runtime: object_string_operand ---");
    emitter.label_global("__rt_object_string_operand");
    match emitter.target.arch {
        Arch::AArch64 => emit_aarch64(emitter, eval_bridge),
        Arch::X86_64 => emit_x86_64(emitter, eval_bridge),
    }
}

/// Emits the AArch64 body.
///
/// Frame (144 bytes): `[sp,#0]` receiver, `[sp,#8]`/`[sp,#16]` converted string,
/// `[sp,#24]`/`[sp,#32]` saved cycle-detection state, `[sp,#40]`/`[sp,#48]` the other string,
/// `[sp,#64..#128]` two owner guards, `[sp,#128]` saved `x29`/`x30`.
fn emit_aarch64(emitter: &mut Emitter, eval_bridge: bool) {
    emitter.instruction("sub sp, sp, #144");                                    // allocate the conversion frame
    emitter.instruction("stp x29, x30, [sp, #128]");                            // save frame pointer and return address
    emitter.instruction("add x29, sp, #128");                                   // establish the conversion frame pointer
    emitter.instruction("str x0, [sp, #0]");                                    // save the receiver across the probes and the method call
    emitter.instruction("stp x1, x2, [sp, #40]");                               // save the borrowed string operand

    // -- a class without __toString() is not comparable with a string --
    if eval_bridge {
        abi::emit_eval_object_has_to_string(emitter, "x0");
        emitter.instruction("cbnz x0, __rt_oso_convert");                       // an eval class converts through its own or inherited method
        emitter.instruction("ldr x0, [sp, #0]");                                // reload the native receiver after the bridge probe
    }
    emitter.instruction("ldr x11, [x0]");                                       // load the runtime class id of the receiver
    abi::emit_load_symbol_to_reg(emitter, "x10", "_class_tostring_count", 0);
    emitter.instruction("cmp x11, x10");                                        // is the class id inside the generated method table?
    emitter.instruction("b.hs __rt_oso_missing");                               // synthetic (negative) and out-of-range ids have no native method
    abi::emit_symbol_address(emitter, "x10", "_class_tostring_ptrs");
    emitter.instruction("ldr x10, [x10, x11, lsl #3]");                         // read the concrete or inherited __toString() entry
    emitter.instruction("cbz x10, __rt_oso_missing");                           // the class declares no string conversion

    // -- run the method while this frame keeps its receiver alive --
    emitter.label("__rt_oso_convert");
    abi::emit_load_symbol_to_reg(emitter, "x11", GUARD_OBJECT_SYMBOL, 0);
    abi::emit_load_symbol_to_reg(emitter, "x12", GUARD_DEPTH_SYMBOL, 0);
    emitter.instruction("stp x11, x12, [sp, #24]");                             // save the outer comparison's cycle-detection state
    emitter.instruction("ldp x1, x2, [sp, #40]");                               // reload the borrowed string operand
    emitter.instruction("bl __rt_str_dup_owned");                               // copy it before the method can release its storage
    emitter.instruction("str x1, [sp, #40]");                                   // the comparison uses the owned copy
    abi::emit_guard_owned_at_stack(emitter, "x1", RELEASE_OWNED, 96);
    emitter.instruction("ldr x0, [sp, #0]");                                    // reload the borrowed receiver
    emitter.instruction("bl __rt_incref");                                      // keep it alive even if the method drops every other reference
    emitter.instruction("ldr x9, [sp, #0]");                                    // reload the receiver this frame now co-owns
    abi::emit_guard_owned_at_stack(emitter, "x9", RELEASE_OWNED, 64);
    emitter.instruction("mov x0, #6");                                          // select the raw object record of the string converter
    emitter.instruction("ldr x1, [sp, #0]");                                    // pass the receiver
    emitter.instruction("mov x2, #0");                                          // let the bridge recover an eval object's own context
    emitter.instruction("bl __rt_sprintf_mixed_to_string");                     // x0 = owner, x1 = bytes, x2 = length, or throw
    emitter.instruction("stp x1, x2, [sp, #8]");                                // save the owned conversion result
    abi::emit_unguard_owned_at_stack(emitter, 64);

    // -- releasing the receiver may run a destructor that throws --
    emitter.instruction("ldr x9, [sp, #8]");                                    // reload the owned string
    abi::emit_guard_owned_at_stack(emitter, "x9", RELEASE_OWNED, 64);
    emitter.instruction("ldr x0, [sp, #0]");                                    // reload the co-owned receiver
    emitter.instruction("bl __rt_decref_any");                                  // drop this frame's reference to the receiver
    abi::emit_unguard_owned_at_stack(emitter, 64);
    emitter.instruction("ldp x11, x12, [sp, #24]");                             // reload the outer comparison's cycle-detection state
    abi::emit_store_reg_to_symbol(emitter, "x11", GUARD_OBJECT_SYMBOL, 0);
    abi::emit_store_reg_to_symbol(emitter, "x12", GUARD_DEPTH_SYMBOL, 0);
    abi::emit_unguard_owned_at_stack(emitter, 96);
    emitter.instruction("ldp x1, x2, [sp, #8]");                                // return the owned string
    emitter.instruction("ldr x3, [sp, #40]");                                   // return the owned copy of the other string
    emitter.instruction("mov x0, #1");                                          // report a converted operand
    emitter.instruction("b __rt_oso_done");                                     // share the frame teardown

    emitter.label("__rt_oso_missing");
    emitter.instruction("mov x0, #0");                                          // report an operand PHP cannot compare with a string
    emitter.label("__rt_oso_done");
    emitter.instruction("ldp x29, x30, [sp, #128]");                            // restore frame pointer and return address
    emitter.instruction("add sp, sp, #144");                                    // release the conversion frame
    emitter.instruction("ret");                                                 // return the flag and string pair
}

/// Emits the x86_64 body.
///
/// Frame (128 bytes below `rbp`): `[rbp-8]` receiver, `[rbp-16]`/`[rbp-24]` converted string,
/// `[rbp-32]`/`[rbp-40]` saved cycle-detection state, `[rbp-48]`/`[rbp-56]` the other string,
/// and two owner guards in the bottom 64 bytes. The reservation keeps `rsp` 16-byte aligned for the nested calls.
fn emit_x86_64(emitter: &mut Emitter, eval_bridge: bool) {
    emitter.instruction("push rbp");                                            // save the caller frame pointer
    emitter.instruction("mov rbp, rsp");                                        // establish the conversion frame pointer
    emitter.instruction("sub rsp, 128");                                        // allocate the aligned conversion frame
    emitter.instruction("mov QWORD PTR [rbp - 8], rdi");                        // save the receiver across the probes and the method call
    emitter.instruction("mov QWORD PTR [rbp - 48], rsi");                       // save the borrowed string operand bytes
    emitter.instruction("mov QWORD PTR [rbp - 56], rdx");                       // save the borrowed string operand length

    // -- a class without __toString() is not comparable with a string --
    if eval_bridge {
        abi::emit_eval_object_has_to_string(emitter, "rdi");
        emitter.instruction("test rax, rax");                                   // does the receiver belong to a convertible eval class?
        emitter.instruction("jnz __rt_oso_convert");                            // an eval class converts through its own or inherited method
        emitter.instruction("mov rdi, QWORD PTR [rbp - 8]");                    // reload the native receiver after the bridge probe
    }
    emitter.instruction("mov rcx, QWORD PTR [rdi]");                            // load the runtime class id of the receiver
    abi::emit_load_symbol_to_reg(emitter, "r10", "_class_tostring_count", 0);
    emitter.instruction("cmp rcx, r10");                                        // is the class id inside the generated method table?
    emitter.instruction("jae __rt_oso_missing");                                // synthetic (negative) and out-of-range ids have no native method
    abi::emit_symbol_address(emitter, "r10", "_class_tostring_ptrs");
    emitter.instruction("cmp QWORD PTR [r10 + rcx * 8], 0");                    // is there a concrete or inherited __toString() entry?
    emitter.instruction("je __rt_oso_missing");                                 // the class declares no string conversion

    // -- run the method while this frame keeps its receiver alive --
    emitter.label("__rt_oso_convert");
    abi::emit_load_symbol_to_reg(emitter, "r10", GUARD_OBJECT_SYMBOL, 0);
    emitter.instruction("mov QWORD PTR [rbp - 32], r10");                       // save the outer comparison's remembered object
    abi::emit_load_symbol_to_reg(emitter, "r10", GUARD_DEPTH_SYMBOL, 0);
    emitter.instruction("mov QWORD PTR [rbp - 40], r10");                       // save the depth that object was seeded at
    emitter.instruction("mov rax, QWORD PTR [rbp - 48]");                       // reload the borrowed string operand bytes
    emitter.instruction("mov rdx, QWORD PTR [rbp - 56]");                       // reload its length
    emitter.instruction("call __rt_str_dup_owned");                             // copy it before the method can release its storage
    emitter.instruction("mov QWORD PTR [rbp - 48], rax");                       // the comparison uses the owned copy
    abi::emit_guard_owned_at_stack(emitter, "rax", RELEASE_OWNED, 32);
    emitter.instruction("mov rax, QWORD PTR [rbp - 8]");                        // reload the borrowed receiver
    emitter.instruction("call __rt_incref");                                    // keep it alive even if the method drops every other reference
    emitter.instruction("mov rax, QWORD PTR [rbp - 8]");                        // reload the receiver this frame now co-owns
    abi::emit_guard_owned_at_stack(emitter, "rax", RELEASE_OWNED, 0);
    emitter.instruction("mov edi, 6");                                          // select the raw object record of the string converter
    emitter.instruction("mov rsi, QWORD PTR [rbp - 8]");                        // pass the receiver
    emitter.instruction("xor edx, edx");                                        // let the bridge recover an eval object's own context
    emitter.instruction("call __rt_sprintf_mixed_to_string");                   // rax = bytes, rdx = length, rcx = owner, or throw
    emitter.instruction("mov QWORD PTR [rbp - 16], rax");                       // save the owned conversion result pointer
    emitter.instruction("mov QWORD PTR [rbp - 24], rdx");                       // save the conversion result length
    abi::emit_unguard_owned_at_stack(emitter, 0);

    // -- releasing the receiver may run a destructor that throws --
    emitter.instruction("mov rax, QWORD PTR [rbp - 16]");                       // reload the owned string
    abi::emit_guard_owned_at_stack(emitter, "rax", RELEASE_OWNED, 0);
    emitter.instruction("mov rax, QWORD PTR [rbp - 8]");                        // reload the co-owned receiver
    emitter.instruction("call __rt_decref_any");                                // drop this frame's reference to the receiver
    abi::emit_unguard_owned_at_stack(emitter, 0);
    emitter.instruction("mov r10, QWORD PTR [rbp - 32]");                       // reload the outer comparison's remembered object
    abi::emit_store_reg_to_symbol(emitter, "r10", GUARD_OBJECT_SYMBOL, 0);
    emitter.instruction("mov r10, QWORD PTR [rbp - 40]");                       // reload the depth that object was seeded at
    abi::emit_store_reg_to_symbol(emitter, "r10", GUARD_DEPTH_SYMBOL, 0);
    abi::emit_unguard_owned_at_stack(emitter, 32);
    emitter.instruction("mov rdi, QWORD PTR [rbp - 16]");                       // return the owned string bytes
    emitter.instruction("mov rdx, QWORD PTR [rbp - 24]");                       // return the string length
    emitter.instruction("mov rsi, QWORD PTR [rbp - 48]");                       // return the owned copy of the other string
    emitter.instruction("mov eax, 1");                                          // report a converted operand
    emitter.instruction("jmp __rt_oso_done");                                   // share the frame teardown

    emitter.label("__rt_oso_missing");
    emitter.instruction("xor eax, eax");                                        // report an operand PHP cannot compare with a string
    emitter.label("__rt_oso_done");
    emitter.instruction("mov rsp, rbp");                                        // release the conversion frame
    emitter.instruction("pop rbp");                                             // restore the caller frame pointer
    emitter.instruction("ret");                                                 // return the flag and string pair
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::codegen_support::platform::Target;

    /// Verifies every target probes the class before converting, holds both operands across
    /// the method, and asks the eval bridge only when the runtime links it.
    #[test]
    fn object_string_operand_probes_then_retains_on_every_target() {
        for name in ["macos-aarch64", "ios-arm64", "ios-sim-arm64", "linux-aarch64", "linux-x86_64"] {
            for eval_bridge in [false, true] {
                let mut emitter = Emitter::new(Target::parse(name).unwrap());
                emit_object_string_operand(&mut emitter, eval_bridge);
                let asm = emitter.output();
                let position = |needle: &str| {
                    asm.find(needle).unwrap_or_else(|| panic!("{name}: missing {needle}\n{asm}"))
                };
                assert!(position("_class_tostring_ptrs") < position("__rt_incref"), "{name}");
                assert!(position("__rt_str_dup_owned") < position("__rt_incref"), "{name}");
                assert!(position("__rt_incref") < position("__rt_sprintf_mixed_to_string"), "{name}");
                assert!(position("__rt_sprintf_mixed_to_string") < position("__rt_decref_any"), "{name}");
                assert_eq!(asm.matches("__rt_exception_guard_owned").count(), 3, "{name}");
                assert_eq!(asm.matches("__rt_exception_unguard_owned").count(), 3, "{name}");
                assert_eq!(
                    asm.contains("__elephc_eval_dynamic_object_has_to_string"),
                    eval_bridge,
                    "{name}"
                );
            }
        }
    }

    /// Verifies AArch64 keeps the class id and the saved cycle-detection state out of `x9` and
    /// `x10`, which the symbol helpers overwrite while computing addresses.
    #[test]
    fn aarch64_values_survive_symbol_address_scratch() {
        for name in ["macos-aarch64", "ios-arm64", "linux-aarch64"] {
            let mut emitter = Emitter::new(Target::parse(name).unwrap());
            emit_object_string_operand(&mut emitter, false);
            let asm = emitter.output();
            for needle in [
                "ldr x11, [x0]",
                "cmp x11, x10",
                "ldr x10, [x10, x11, lsl #3]",
                "stp x11, x12, [sp, #24]",
                "ldp x11, x12, [sp, #24]",
            ] {
                assert!(asm.contains(needle), "{name}: missing {needle}\n{asm}");
            }
        }
    }
}
