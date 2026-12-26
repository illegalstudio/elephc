//! Purpose:
//! Retires the native temporaries used when rebuilding a padded int-keyed hash.
//!
//! Called from:
//! - The compiler runtime's array_pad helper after padding an extracted packed list.
//!
//! Key details:
//! - The packed result and empty union input retire after their retained entries enter the hash.

use crate::{Arch, Emitter, ValueTag, emit_load_value_tag};

/// Transfers privately padded values into an int-keyed hash and retires the temporary containers.
///
/// The hash-pad adapter has reserved a native runtime frame. The result remains in the native
/// integer result register, and every temporary after the pad call has one retirement.
pub fn emit_finish(emitter: &mut impl Emitter) {
    match emitter.arch() {
        Arch::AArch64 => {
            emitter.instruction("str x0, [sp, #32]");                           // save the padded list
            emitter.instruction("ldr x0, [sp, #24]");                           // the extracted list is still owned by this helper
            emitter.instruction("bl __rt_decref_array");                        // release the extracted list now that its values were copied
            emitter.instruction("mov x0, #16");                                 // initial capacity of the hash that receives the padded list
            emit_load_value_tag(emitter, "x1", ValueTag::MIXED);
            emitter.instruction("bl __rt_hash_new");                            // allocate the empty union operand
            emitter.instruction("str x0, [sp, #40]");                           // save the empty hash for its release
            emitter.instruction("mov x1, x0");                                  // pass the empty hash as the right union operand
            emitter.instruction("ldr x0, [sp, #32]");                           // pass the padded list as the left union operand
            emitter.instruction("bl __rt_array_hash_union");                    // copy the padded values under keys 0..n-1
            emitter.instruction("str x0, [sp, #48]");                           // save the result hash across the releases
            emitter.instruction("ldr x0, [sp, #40]");                           // reload the empty union operand
            emitter.instruction("bl __rt_decref_hash");                         // the union borrowed it, so release it now
            emitter.instruction("ldr x0, [sp, #32]");                           // reload the padded list
            emitter.instruction("bl __rt_decref_array");                        // the union copied its values, so release it now
            emitter.instruction("ldr x0, [sp, #48]");                           // return the int-keyed result hash
        }
        Arch::X86_64 => {
            emitter.instruction("mov r11, rax");                                // keep the padded list across the source release
            emitter.instruction("mov rax, QWORD PTR [rbp - 32]");               // x86 decref reads the extracted list from rax
            emitter.instruction("mov QWORD PTR [rbp - 32], r11");               // save the padded list
            emitter.instruction("call __rt_decref_array");                      // release the extracted list now that its values were copied
            emitter.instruction("mov edi, 16");                                 // initial capacity of the hash that receives the padded list
            emit_load_value_tag(emitter, "esi", ValueTag::MIXED);
            emitter.instruction("call __rt_hash_new");                          // allocate the empty union operand
            emitter.instruction("mov QWORD PTR [rbp - 40], rax");               // save the empty hash for its release
            emitter.instruction("mov rsi, rax");                                // pass the empty hash as the right union operand
            emitter.instruction("mov rdi, QWORD PTR [rbp - 32]");               // pass the padded list as the left union operand
            emitter.instruction("call __rt_array_hash_union");                  // copy the padded values under keys 0..n-1
            emitter.instruction("mov QWORD PTR [rbp - 48], rax");               // save the result hash across the releases
            emitter.instruction("mov rax, QWORD PTR [rbp - 40]");               // x86 decref reads the empty union operand from rax
            emitter.instruction("call __rt_decref_hash");                       // the union borrowed it, so release it now
            emitter.instruction("mov rax, QWORD PTR [rbp - 32]");               // x86 decref reads the padded list from rax
            emitter.instruction("call __rt_decref_array");                      // the union copied its values, so release it now
            emitter.instruction("mov rax, QWORD PTR [rbp - 48]");               // return the int-keyed result hash
        }
    }
}
