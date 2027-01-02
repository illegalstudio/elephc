//! Purpose:
//! Publishes completed decoded arrays for later references in the same wire stream.
//!
//! Called from:
//! - The target-specific recursive unserialize decoders.
//!
//! Key details:
//! - A context-owned retain keeps registry boxes valid even if hydration discards their data.
//! - Scalars are published too, but only for input that contains an `R:` back-reference.
//! - Only in-bounds slots publish owners; parser completion retires them after restoring context.

use crate::codegen_support::{abi, emit::Emitter, platform::Arch};

/// Registers a boxed array from C argument zero at the zero-based index in C argument one.
/// Returns the original caller-owned box, with a separate lease held until context completion.
pub(super) fn emit_register_array(emitter: &mut Emitter) {
    let result = abi::int_result_reg(emitter);
    emitter.blank();
    emitter.label_global("__rt_unserialize_register_array");
    abi::emit_frame_prologue(emitter, 32);
    abi::store_at_offset(emitter, abi::int_arg_reg_name(emitter.target, 0), 8);
    abi::store_at_offset(emitter, abi::int_arg_reg_name(emitter.target, 1), 16);
    abi::load_at_offset(emitter, abi::secondary_scratch_reg(emitter), 16);
    match emitter.target.arch {
        Arch::AArch64 => {
            abi::emit_symbol_address(emitter, "x11", "_unser_cap");
            emitter.instruction("ldr x11, [x11]");                              // bound publication to the physical registry capacity
            emitter.instruction("cmp x10, x11");                                // test the reserved index before computing an address
            emitter.instruction("b.hs __rt_unserialize_register_array_done");   // overflow values have no registry lease
            abi::emit_symbol_address(emitter, "x11", "_unser_values_ptr");
            emitter.instruction("ldr x11, [x11]");                              // current values buffer
            abi::load_at_offset(emitter, result, 8);
            emitter.instruction("str x0, [x11, x10, lsl #3]");                  // publish the stable Mixed box for subsequent references
        }
        Arch::X86_64 => {
            emitter.instruction("cmp r10, QWORD PTR [rip + _unser_cap]");       // test the reserved index before computing an address
            emitter.instruction("jae __rt_unserialize_register_array_done");    // overflow values have no registry lease
            abi::emit_symbol_address(emitter, "r11", "_unser_values_ptr");
            emitter.instruction("mov r11, QWORD PTR [r11]");                    // current values buffer
            abi::load_at_offset(emitter, result, 8);
            emitter.instruction("mov QWORD PTR [r11 + r10*8], rax");            // publish the stable Mixed box for subsequent references
        }
    }
    abi::emit_call_label(emitter, "__rt_incref");
    abi::load_at_offset(emitter, result, 8);
    abi::emit_call_label(emitter, "__rt_unserialize_defer_data");
    emitter.label("__rt_unserialize_register_array_done");
    abi::load_at_offset(emitter, result, 8);
    abi::emit_frame_restore(emitter, 32);
    abi::emit_return(emitter);
}

/// Publishes any other value the decoder is about to return, so a later `R:` can read it.
///
/// Runs at the decoder's shared return with the box and the new position in its result
/// registers. Arrays and objects have already published themselves.
pub(super) fn emit_keep_value(emitter: &mut Emitter) {
    match emitter.target.arch {
        Arch::AArch64 => {
            abi::emit_symbol_address(emitter, "x9", "_unser_keeps_values");
            emitter.instruction("ldr x9, [x9]");                                // did the preflight meet an R: back-reference?
            emitter.instruction("cbz x9, __rt_unser_at_value_kept");            // no: nothing can read a scalar again
            emitter.instruction("cbz x0, __rt_unser_at_value_kept");            // a failed parse has no value
            emitter.instruction("ldr x9, [sp, #88]");                           // index reserved for this value
            abi::emit_symbol_address(emitter, "x10", "_unser_cap");
            emitter.instruction("ldr x10, [x10]");                              // physical registry capacity
            emitter.instruction("cmp x9, x10");                                 // is the index inside the registry?
            emitter.instruction("b.hs __rt_unser_at_value_kept");               // back-references and overflow values own no slot
            abi::emit_symbol_address(emitter, "x10", "_unser_values_ptr");
            emitter.instruction("ldr x10, [x10]");                              // current values buffer
            emitter.instruction("ldr x10, [x10, x9, lsl #3]");                  // is the value already published?
            emitter.instruction("cbnz x10, __rt_unser_at_value_kept");          // arrays and objects published themselves
            emitter.instruction("str x1, [sp, #8]");                            // keep the new position across the call
            emitter.instruction("mov x1, x9");                                  // pass the reserved index
            emitter.instruction("bl __rt_unserialize_register_array");          // publish the box with its own lease
            emitter.instruction("ldr x1, [sp, #8]");                            // reload the new position
        }
        Arch::X86_64 => {
            abi::emit_load_symbol_to_reg(emitter, "r10", "_unser_keeps_values", 0);
            emitter.instruction("test r10, r10");                               // did the preflight meet an R: back-reference?
            emitter.instruction("jz __rt_unser_at_value_kept");                 // no: nothing can read a scalar again
            emitter.instruction("test rax, rax");                               // did the parse succeed?
            emitter.instruction("jz __rt_unser_at_value_kept");                 // a failed parse has no value
            emitter.instruction("mov rsi, QWORD PTR [rbp - 88]");               // index reserved for this value
            emitter.instruction("cmp rsi, QWORD PTR [rip + _unser_cap]");       // is the index inside the registry?
            emitter.instruction("jae __rt_unser_at_value_kept");                // back-references and overflow values own no slot
            abi::emit_symbol_address(emitter, "r11", "_unser_values_ptr");
            emitter.instruction("mov r11, QWORD PTR [r11]");                    // current values buffer
            emitter.instruction("cmp QWORD PTR [r11 + rsi * 8], 0");            // is the value already published?
            emitter.instruction("jne __rt_unser_at_value_kept");                // arrays and objects published themselves
            emitter.instruction("mov QWORD PTR [rbp - 16], rdx");               // keep the new position across the call
            emitter.instruction("mov rdi, rax");                                // pass the value box
            emitter.instruction("call __rt_unserialize_register_array");        // publish the box with its own lease
            emitter.instruction("mov rdx, QWORD PTR [rbp - 16]");               // reload the new position
        }
    }
    emitter.label("__rt_unser_at_value_kept");
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::codegen_support::platform::Target;

    /// Recursive decoders publish completed arrays and use the shared payload-owning clone path.
    #[test]
    fn array_references_publish_and_retain_on_all_targets() {
        for name in ["macos-aarch64", "ios-arm64", "ios-sim-arm64", "linux-aarch64", "linux-x86_64"] {
            let mut emitter = Emitter::new(Target::parse(name).unwrap());
            match emitter.target.arch {
                Arch::AArch64 => super::super::decoder_aarch64::emit_parser(&mut emitter),
                Arch::X86_64 => super::super::decoder_x86_64::emit_parser(&mut emitter),
            }
            let asm = emitter.output();
            let array_close = asm.split_once("__rt_unser_at_array_close:\n").unwrap().1
                .split_once("__rt_unser_at_array_fail:\n").unwrap().0;
            assert!(array_close.contains("__rt_unserialize_register_array"), "{name}");
            let reference = asm.split_once("__rt_unser_at_ref:\n").unwrap().1;
            assert!(reference.contains("__rt_mixed_clone"), "{name}");
            assert!(reference.contains("114"), "{name}: lowercase references stay object-only");
            assert!(!reference.contains("__rt_heap_alloc"), "{name}: no unretained shallow payload copies");
        }
    }

    /// Every ABI bounds publication and retains the registry owner before deferring its release.
    #[test]
    fn completed_array_registry_owners_are_bounded_on_all_targets() {
        for name in ["macos-aarch64", "ios-arm64", "ios-sim-arm64", "linux-aarch64", "linux-x86_64"] {
            let mut emitter = Emitter::new(Target::parse(name).unwrap());
            emit_register_array(&mut emitter);
            let asm = emitter.output();
            assert!(asm.find("_unser_cap").unwrap() < asm.find("_unser_values").unwrap(), "{name}");
            assert!(asm.find("_unser_values").unwrap() < asm.find("__rt_incref").unwrap(), "{name}");
            assert!(asm.find("__rt_incref").unwrap() < asm.find("__rt_unserialize_defer_data").unwrap(), "{name}");
        }
    }
}
