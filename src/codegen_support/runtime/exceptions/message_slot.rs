//! Purpose:
//! Emits the two shared routines behind a boxed Throwable `$message` slot.
//!
//! Called from:
//! - `emit_throwable_initialize`, so they travel with the Throwable initializers.
//!
//! Key details:
//! - php's `Exception::$message` is untyped. A program that stores a non-string in it declares the
//!   slot as a boxed `mixed` (see `throwable_layout::message_slot_is_boxed`): the pointer word at
//!   payload offset 8 then holds an owned Mixed box (zero reads as the empty string) and the
//!   length word is unused.
//! - `__rt_throwable_message_box` is the store half. Native producers stage the raw string pointer
//!   in the length word and call it with the Throwable and the byte length on the stack; it
//!   persists the string, boxes it, installs the box and releases whatever the slot held. It
//!   preserves every general and float argument register, because the producers call it between
//!   instructions of a longer sequence. Both words are staged on the stack by the caller, so the
//!   routine needs no register contract of its own.
//! - `__rt_throwable_message_string` is the native reader half: the Throwable in the integer
//!   result register, the string it holds (cast the way php's string conversion casts) in the
//!   string result registers. The result is borrowed.
//! - Neither routine is reached by a program whose slot is raw, so the linker drops them.

use crate::codegen_support::{abi, emit::Emitter, platform::Arch};

/// Frame bytes of the AArch64 boxing routine: x0-x15 (128), d0-d7 (64), one spill slot at 192 and the 16-byte footer.
const BOX_FRAME: usize = 224;

/// Emits `__rt_throwable_message_box` and `__rt_throwable_message_string` for the target.
///
/// Only a program whose slot is boxed carries them: any other program's assembly is exactly what
/// it was before the slot could be boxed.
pub fn emit_throwable_message_slot(emitter: &mut Emitter) {
    if !crate::codegen_support::throwable_layout::message_slot_is_boxed() {
        return;
    }
    emit_message_box(emitter);
    emit_message_string(emitter);
}

/// Emits `__rt_throwable_message_box(object, length on the stack)`.
fn emit_message_box(emitter: &mut Emitter) {
    emitter.blank();
    emitter.comment("--- runtime: throwable_message_box ---");
    emitter.label_global("__rt_throwable_message_box");
    match emitter.target.arch {
        Arch::AArch64 => {
            abi::emit_frame_prologue(emitter, BOX_FRAME);
            for pair in 0..8usize {
                emitter.instruction(&format!("stp x{}, x{}, [sp, #{}]", pair * 2, pair * 2 + 1, pair * 16)); // keep the caller's integer registers
            }
            for pair in 0..4usize {
                emitter.instruction(&format!("stp d{}, d{}, [sp, #{}]", pair * 2, pair * 2 + 1, 128 + pair * 16)); // keep the caller's float argument registers
            }
            emitter.instruction("ldr x9, [x29, #16]");                          // the Throwable the caller staged a raw message in
            emitter.instruction("ldr x1, [x9, #16]");                           // the staged string pointer
            emitter.instruction("ldr x2, [x29, #24]");                          // the message byte length
            emitter.instruction("bl __rt_str_persist");                         // the box owns its own copy of the bytes
            crate::codegen_support::value_boxing::emit_box_current_owned_value_as_mixed(
                emitter,
                &crate::types::PhpType::Str,
            );
            emitter.instruction("ldr x9, [x29, #16]");                          // reload the Throwable after the allocation
            emitter.instruction("ldr x10, [x9, #8]");                           // the box (or zero word) the slot held until now
            emitter.instruction("ldr x11, [x9, #16]");                          // the staged raw string the box copied
            emitter.instruction("str x11, [sp, #192]");                         // keep it across the release call
            emitter.instruction("str x0, [x9, #8]");                            // publish the new box before releasing the old owner
            emitter.instruction("str xzr, [x9, #16]");                          // the length word is unused once boxed
            emitter.instruction("mov x0, x10");                                 // release the displaced owner
            emitter.instruction("bl __rt_decref_any");                          // a zero word is a no-op
            emitter.instruction("ldr x0, [sp, #192]");                          // the staged raw string: heap-owned when the producer persisted it
            emitter.instruction("bl __rt_heap_free_safe");                      // free it; a static literal is ignored
            for pair in 0..8usize {
                emitter.instruction(&format!("ldp x{}, x{}, [sp, #{}]", pair * 2, pair * 2 + 1, pair * 16)); // restore the caller's integer registers
            }
            for pair in 0..4usize {
                emitter.instruction(&format!("ldp d{}, d{}, [sp, #{}]", pair * 2, pair * 2 + 1, 128 + pair * 16)); // restore the caller's float argument registers
            }
            abi::emit_frame_restore(emitter, BOX_FRAME);
            abi::emit_return(emitter);
        }
        Arch::X86_64 => {
            emitter.instruction("push rbp");                                    // standard frame: the caller's stack alignment is unknown
            emitter.instruction("mov rbp, rsp");                                // anchor the staged arguments at [rbp + 16] and [rbp + 24]
            emitter.instruction("sub rsp, 224");                                // room for nine integer and eight float registers
            emitter.instruction("and rsp, -16");                                // calls below need a 16-byte aligned stack
            for (index, reg) in ["rax", "rcx", "rdx", "rsi", "rdi", "r8", "r9", "r10", "r11"].iter().enumerate() {
                emitter.instruction(&format!("mov QWORD PTR [rsp + {}], {}", index * 8, reg)); // keep the caller's integer registers
            }
            for index in 0..8usize {
                emitter.instruction(&format!("movdqu XMMWORD PTR [rsp + {}], xmm{}", 80 + index * 16, index)); // keep the caller's float registers
            }
            emitter.instruction("mov r11, QWORD PTR [rbp + 16]");               // the Throwable the caller staged a raw message in
            emitter.instruction("mov rax, QWORD PTR [r11 + 16]");               // the staged string pointer
            emitter.instruction("mov rdx, QWORD PTR [rbp + 24]");               // the message byte length
            emitter.instruction("call __rt_str_persist");                       // the box owns its own copy of the bytes
            crate::codegen_support::value_boxing::emit_box_current_owned_value_as_mixed(
                emitter,
                &crate::types::PhpType::Str,
            );
            emitter.instruction("mov r11, QWORD PTR [rbp + 16]");               // reload the Throwable after the allocation
            emitter.instruction("mov r10, QWORD PTR [r11 + 8]");                // the box (or zero word) the slot held until now
            emitter.instruction("mov rcx, QWORD PTR [r11 + 16]");               // the staged raw string the box copied
            emitter.instruction("mov QWORD PTR [rsp + 200], rcx");              // keep it across the release call
            emitter.instruction("mov QWORD PTR [r11 + 8], rax");                // publish the new box before releasing the old owner
            emitter.instruction("mov QWORD PTR [r11 + 16], 0");                 // the length word is unused once boxed
            emitter.instruction("mov rax, r10");                                // release the displaced owner
            emitter.instruction("call __rt_decref_any");                        // a zero word is a no-op
            emitter.instruction("mov rax, QWORD PTR [rsp + 200]");              // the staged raw string: heap-owned when the producer persisted it
            emitter.instruction("call __rt_heap_free_safe");                    // free it; a static literal is ignored
            for (index, reg) in ["rax", "rcx", "rdx", "rsi", "rdi", "r8", "r9", "r10", "r11"].iter().enumerate() {
                emitter.instruction(&format!("mov {}, QWORD PTR [rsp + {}]", reg, index * 8)); // restore the caller's integer registers
            }
            for index in 0..8usize {
                emitter.instruction(&format!("movdqu xmm{}, XMMWORD PTR [rsp + {}]", index, 80 + index * 16)); // restore the caller's float registers
            }
            emitter.instruction("mov rsp, rbp");                                // drop the frame
            emitter.instruction("pop rbp");                                     // restore the caller's frame pointer
            abi::emit_return(emitter);
        }
    }
}

/// Emits `__rt_throwable_message_string(object) -> string`.
fn emit_message_string(emitter: &mut Emitter) {
    emitter.blank();
    emitter.comment("--- runtime: throwable_message_string ---");
    emitter.label_global("__rt_throwable_message_string");
    match emitter.target.arch {
        Arch::AArch64 => {
            abi::emit_frame_prologue(emitter, 32);
            emitter.instruction("str x0, [sp, #0]");                            // keep the Throwable for the empty-slot answer
            emitter.instruction("ldr x9, [x0, #8]");                            // the stored Mixed box, or zero for the empty string
            emitter.instruction("cbz x9, __rt_throwable_message_string_empty"); // a native allocation that never stored a message
            emitter.instruction("str x9, [sp, #8]");                            // keep the box for the conversion
            emitter.instruction("mov x0, x9");                                  // probe the stored value's tag
            emitter.instruction("bl __rt_mixed_unbox");                         // x0 = tag, x1/x2 = payload words
            emitter.instruction("cmp x0, #1");                                  // a string is answered as it lies in the box (borrowed): the cast would copy it
            emitter.instruction("b.eq __rt_throwable_message_string_done");     // x1/x2 already hold the string
            emitter.instruction("ldr x0, [sp, #8]");                            // any other value goes through php's string conversion
            emitter.instruction("bl __rt_mixed_cast_string");                   // scratch result, never an owned copy
            emitter.instruction("b __rt_throwable_message_string_done");        // the cast answered the string registers
            emitter.label("__rt_throwable_message_string_empty");
            emitter.instruction("ldr x1, [sp, #0]");                            // any readable address serves an empty string
            emitter.instruction("mov x2, #0");                                  // zero length
            emitter.label("__rt_throwable_message_string_done");
            abi::emit_frame_restore(emitter, 32);
            abi::emit_return(emitter);
        }
        Arch::X86_64 => {
            emitter.instruction("push rbp");                                    // standard frame: the caller's stack alignment is unknown
            emitter.instruction("mov rbp, rsp");                                // anchor the frame
            emitter.instruction("sub rsp, 16");                                 // one spill slot
            emitter.instruction("and rsp, -16");                                // calls below need a 16-byte aligned stack
            emitter.instruction("mov QWORD PTR [rsp], rax");                    // keep the Throwable for the empty-slot answer
            emitter.instruction("mov rax, QWORD PTR [rax + 8]");                // the stored Mixed box, or zero for the empty string
            emitter.instruction("test rax, rax");                               // an empty slot?
            emitter.instruction("jz __rt_throwable_message_string_empty");      // a native allocation that never stored a message
            emitter.instruction("mov QWORD PTR [rsp + 8], rax");                // keep the box for the conversion
            emitter.instruction("call __rt_mixed_unbox");                       // rax = tag, rdi/rdx = payload words
            emitter.instruction("cmp rax, 1");                                  // a string is answered as it lies in the box (borrowed): the cast would copy it
            emitter.instruction("jne __rt_throwable_message_string_convert");   // any other value goes through php's string conversion
            emitter.instruction("mov rax, rdi");                                // the string pointer; rdx already holds its length
            emitter.instruction("jmp __rt_throwable_message_string_done");      // answered
            emitter.label("__rt_throwable_message_string_convert");
            emitter.instruction("mov rax, QWORD PTR [rsp + 8]");                // reload the box
            emitter.instruction("call __rt_mixed_cast_string");                 // scratch result, never an owned copy
            emitter.instruction("jmp __rt_throwable_message_string_done");      // the cast answered the string registers
            emitter.label("__rt_throwable_message_string_empty");
            emitter.instruction("mov rax, QWORD PTR [rsp]");                    // any readable address serves an empty string
            emitter.instruction("xor edx, edx");                                // zero length
            emitter.label("__rt_throwable_message_string_done");
            emitter.instruction("mov rsp, rbp");                                // drop the frame
            emitter.instruction("pop rbp");                                     // restore the caller's frame pointer
            abi::emit_return(emitter);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::codegen_support::platform::Target;

    /// A raw slot carries neither routine; a boxed slot carries both on every target.
    #[test]
    fn message_slot_routines_are_emitted_only_for_a_boxed_slot() {
        for name in ["macos-aarch64", "linux-aarch64", "linux-x86_64"] {
            let target = Target::parse(name).unwrap();
            crate::codegen_support::set_throwable_message_boxed(false);
            let mut raw = Emitter::new(target);
            emit_throwable_message_slot(&mut raw);
            assert!(raw.output().trim().is_empty(), "{name}: a raw slot emits nothing");

            crate::codegen_support::set_throwable_message_boxed(true);
            let mut boxed = Emitter::new(target);
            emit_throwable_message_slot(&mut boxed);
            let asm = boxed.output();
            crate::codegen_support::set_throwable_message_boxed(false);
            assert!(asm.contains("__rt_throwable_message_box:"), "{name}");
            assert!(asm.contains("__rt_throwable_message_string:"), "{name}");
            assert!(asm.contains("__rt_str_persist"), "{name}: the box owns a copy of the bytes");
            assert!(asm.contains("__rt_decref_any"), "{name}: the displaced owner is released");
            assert!(asm.contains("__rt_mixed_cast_string"), "{name}: the reader casts like php");
        }
    }
}
