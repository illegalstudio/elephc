//! Purpose:
//! Transfers an escaping eval-destructor Throwable from its owned box into native throw state.
//!
//! Called from:
//! - Native destructor dispatch after the Rust callback has returned status two.
//!
//! Key details:
//! - The input box is consumed and its raw object gains exactly one native exception owner.
//! - No longjmp occurs until every Rust callback frame has returned normally.

use crate::codegen_support::{emit::Emitter, platform::Arch};

/// Emits ownership-balanced boxed-to-native Throwable propagation on every target.
pub fn emit_destructor_throw(emitter: &mut Emitter) {
    emitter.label_global("__rt_throw_boxed_destructor_exception");
    match emitter.target.arch {
        Arch::AArch64 => {
            // -- transfer the box through Memoir's validated ownership kernel --
            emitter.instruction("sub sp, sp, #32");                             // reserve the raw object owner plus frame linkage
            emitter.instruction("stp x29, x30, [sp, #16]");                     // preserve the caller while ownership changes representation
            emitter.instruction("add x29, sp, #16");                            // establish the native transfer frame
            emitter.instruction("bl __rt_throwable_take_boxed");                // consume the box and return one independent raw owner
            emitter.instruction("str x0, [sp, #8]");                            // preserve the transferred owner across exception publication
            // -- publish the new exception before chaining and native unwinding --
            emitter.instruction("ldr x0, [sp, #8]");                            // recover the raw owner acquired above
            elephc_memoir::exception_state::emit_publish_chaining_active(emitter, "x0");
            emitter.instruction("ldp x29, x30, [sp, #16]");                     // restore the caller after consuming every transfer-local owner
            emitter.instruction("add sp, sp, #32");                             // remove the transfer frame before propagating
            emitter.instruction("b __rt_throw_current");                        // the native collector boundary or PHP caller receives the throw
        }
        Arch::X86_64 => {
            // -- transfer the box through Memoir's validated ownership kernel --
            emitter.instruction("push rbp");                                    // preserve the caller and align helper calls
            emitter.instruction("mov rbp, rsp");                                // establish stable transfer-local slots
            emitter.instruction("sub rsp, 16");                                 // reserve the new raw-object owner
            emitter.instruction("call __rt_throwable_take_boxed");              // consume the box and return one independent raw owner
            emitter.instruction("mov QWORD PTR [rbp - 16], rax");               // preserve the transferred owner across exception publication
            // -- publish the new exception before chaining and native unwinding --
            emitter.instruction("mov rax, QWORD PTR [rbp - 16]");               // recover the new raw exception owner
            elephc_memoir::exception_state::emit_publish_chaining_active(emitter, "rax");
            emitter.instruction("leave");                                       // discard transfer storage before propagation
            emitter.instruction("jmp __rt_throw_current");                      // native unwinding begins only after Rust returned
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::codegen_support::platform::Target;

    /// Every target acquires a raw owner before consuming the box and throwing outside Rust.
    #[test]
    fn destructor_throw_transfers_one_boxed_owner_on_every_target() {
        for name in ["macos-aarch64", "ios-arm64", "ios-sim-arm64", "linux-aarch64", "linux-x86_64"] {
            let mut emitter = Emitter::new(Target::parse(name).unwrap());
            emit_destructor_throw(&mut emitter);
            let asm = emitter.output();
            assert!(asm.find("__rt_throwable_take_boxed").unwrap() < asm.find("__rt_throw_current").unwrap(), "{name}");
            assert!(!asm.contains("__rt_mixed_unbox") && !asm.contains("__rt_decref_mixed"), "{name}");
        }
    }
}
