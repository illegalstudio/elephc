//! Purpose:
//! Calls a structural walker for two arrays or two objects while holding both containers.
//!
//! Called from:
//! - The array and object arms in `super`.
//!
//! Key details:
//! - A walk can enter PHP code: an element compared with a string runs `__toString()`, and a
//!   numeric conversion can run a warning handler. That code may overwrite the variable the
//!   container was borrowed from, so the outermost level takes its own references.
//! - Nested levels receive cells their parent walker already owns, and skip the extra work.
//! - Arrays are passed through stack cells, because the original boxes may be freed as well.
//! - Parent frame offsets are AArch64 112 bytes and x86_64 96 bytes.

use crate::codegen_support::{abi, emit::Emitter, platform::Arch};

/// Exception-cleanup routine that releases one owned heap value of any kind.
const RELEASE_OWNED: &str = "__rt_exception_release_owned";

/// Emits a depth-zero comparison through `walker`, or falls through for a nested level.
///
/// `boxed` selects whether the walker takes `Mixed` cells or raw payload pointers. The result
/// is left in the result register and control moves to `__rt_mle_done`. `nested` is the label
/// placed after the held path, where the caller emits its ordinary call.
///
/// Temporary area (128 bytes from the stack pointer): `[0]`/`[24]` the two stack cells, `[48]`
/// the result, `[64]`/`[96]` guards.
pub(super) fn emit_held_container_walk(
    emitter: &mut Emitter,
    walker: &str,
    boxed: bool,
    nested: &str,
) {
    match emitter.target.arch {
        Arch::AArch64 => {
            emitter.instruction("ldr x9, [sp, #16]");                           // reload the current recursion depth
            emitter.instruction(&format!("cbnz x9, {nested}"));                 // a parent walker already owns nested containers
            emitter.instruction("sub sp, sp, #128");                            // reserve two stack cells and their owner guards
            for (tag, cell) in [(72, 0), (48, 24)] {
                emitter.instruction(&format!("ldp x9, x0, [x29, #-{tag}]"));    // load the container tag and payload
                emitter.instruction(&format!("stp x9, x0, [sp, #{cell}]"));     // describe the payload with a stack cell
                emitter.instruction(&format!("str xzr, [sp, #{}]", cell + 16)); // containers have no high payload word
                emitter.instruction("bl __rt_incref");                          // hold the container for the whole walk
                emitter.instruction(&format!("ldr x9, [sp, #{}]", cell + 8));   // reload the held container
                abi::emit_guard_owned_at_stack(emitter, "x9", RELEASE_OWNED, if cell == 0 { 64 } else { 96 });
            }
            if boxed {
                emitter.instruction("mov x0, sp");                              // pass the left stack cell
                emitter.instruction("add x1, sp, #24");                         // pass the right stack cell
            } else {
                emitter.instruction("ldr x0, [sp, #8]");                        // pass the left object
                emitter.instruction("ldr x1, [sp, #32]");                       // pass the right object
            }
            emitter.instruction("mov x2, #1");                                  // the walk is one level below the operands
            abi::emit_call_label(emitter, walker);
            emitter.instruction("str x0, [sp, #48]");                           // save the result across the releases
            for (guard, payload) in [(96, 32), (64, 8)] {
                abi::emit_unguard_owned_at_stack(emitter, guard);
                emitter.instruction(&format!("ldr x0, [sp, #{payload}]"));      // reload the held container
                emitter.instruction("bl __rt_decref_any");                      // drop this frame's reference
            }
            emitter.instruction("ldr x0, [sp, #48]");                           // restore the comparison result
            emitter.instruction("add sp, sp, #128");                            // retire the stack cells
            emitter.instruction("b __rt_mle_done");                             // return the structural result
        }
        Arch::X86_64 => {
            emitter.instruction("cmp QWORD PTR [rbp - 24], 0");                 // is this the outermost comparison level?
            emitter.instruction(&format!("jne {nested}"));                      // a parent walker already owns nested containers
            emitter.instruction("sub rsp, 128");                                // reserve two stack cells and their owner guards
            for (tag, cell) in [(32, 0), (56, 24)] {
                emitter.instruction(&format!("mov rax, QWORD PTR [rbp - {tag}]")); // load the container tag
                emitter.instruction(&format!("mov QWORD PTR [rsp + {cell}], rax")); // store it in a stack cell
                emitter.instruction(&format!("mov rax, QWORD PTR [rbp - {}]", tag + 8)); // load the container payload
                emitter.instruction(&format!("mov QWORD PTR [rsp + {}], rax", cell + 8)); // describe the payload with the stack cell
                emitter.instruction(&format!("mov QWORD PTR [rsp + {}], 0", cell + 16)); // containers have no high payload word
                emitter.instruction("call __rt_incref");                        // hold the container for the whole walk
                emitter.instruction(&format!("mov rax, QWORD PTR [rsp + {}]", cell + 8)); // reload the held container
                abi::emit_guard_owned_at_stack(emitter, "rax", RELEASE_OWNED, if cell == 0 { 64 } else { 96 });
            }
            if boxed {
                emitter.instruction("mov rdi, rsp");                            // pass the left stack cell
                emitter.instruction("lea rsi, [rsp + 24]");                     // pass the right stack cell
            } else {
                emitter.instruction("mov rdi, QWORD PTR [rsp + 8]");            // pass the left object
                emitter.instruction("mov rsi, QWORD PTR [rsp + 32]");           // pass the right object
            }
            emitter.instruction("mov edx, 1");                                  // the walk is one level below the operands
            abi::emit_call_label(emitter, walker);
            emitter.instruction("mov QWORD PTR [rsp + 48], rax");               // save the result across the releases
            for (guard, payload) in [(96, 32), (64, 8)] {
                abi::emit_unguard_owned_at_stack(emitter, guard);
                emitter.instruction(&format!("mov rax, QWORD PTR [rsp + {payload}]")); // reload the held container
                emitter.instruction("call __rt_decref_any");                    // drop this frame's reference
            }
            emitter.instruction("mov rax, QWORD PTR [rsp + 48]");               // restore the comparison result
            emitter.instruction("add rsp, 128");                                // retire the stack cells
            emitter.instruction("jmp __rt_mle_done");                           // return the structural result
        }
    }
    emitter.label(nested);
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::codegen_support::platform::Target;

    /// Verifies every target retains and guards both containers before the walk and releases
    /// them after it.
    #[test]
    fn outermost_walk_holds_both_containers_on_every_target() {
        for name in ["macos-aarch64", "ios-arm64", "ios-sim-arm64", "linux-aarch64", "linux-x86_64"] {
            let mut emitter = Emitter::new(Target::parse(name).unwrap());
            emit_held_container_walk(&mut emitter, "__rt_test_walker", true, "__rt_test_nested");
            let asm = emitter.output();
            for helper in ["__rt_incref", "__rt_exception_guard_owned", "__rt_exception_unguard_owned", "__rt_decref_any"] {
                assert_eq!(asm.matches(helper).count(), 2, "{name}: {helper}\n{asm}");
            }
            let walk = asm.find("__rt_test_walker").unwrap();
            assert!(asm.rfind("__rt_exception_guard_owned").unwrap() < walk, "{name}");
            assert!(walk < asm.find("__rt_decref_any").unwrap(), "{name}");
        }
    }
}
