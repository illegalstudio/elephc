//! Purpose:
//! Emits `__rt_str_new_owned`, the direct owned-heap string allocation used by string
//! transforms that can write their result exactly once.
//!
//! Called from:
//! - `elephc::codegen_support::runtime::emitters::emit_runtime()` via
//!   `elephc::codegen_support::runtime::strings`.
//!
//! Key details:
//! - Input: `x0` (AArch64) / `rax` (x86_64) = payload byte count.
//! - Output: `x0` / `rax` = payload pointer of a heap block stamped as heap kind 1
//!   (owned elephc string), ready to be filled by the caller.
//! - Requests above `_heap_max` take the same PHP allocation-overflow fatal as
//!   `__rt_concat_reserve`; the allocator rounds the payload to eight bytes.
//! - Callers must save their live state first: the allocator clobbers caller-saved
//!   registers on both targets.

use crate::{abi, Arch, Emitter};

/// Replaces a work allocation with a larger one, preserving its initialized prefix.
///
/// Inputs use sp/rsp-relative spills and the requested capacity in the native result.
/// Returns the replacement in x9/r9 and installs it in the owner slot.
pub fn emit_replace_work_buffer(
    emitter: &mut impl Emitter, owner: usize, length: usize, replacement: usize,
) {
    emit_allocate_owned_string(emitter);
    match emitter.arch() {
        Arch::AArch64 => {
            emitter.instruction(&format!("str x0, [sp, #{replacement}]"));      // park the new owner until the copy and release complete
            emitter.instruction(&format!("ldr x1, [sp, #{owner}]"));            // load the old data pointer
            emitter.instruction(&format!("ldr x2, [sp, #{length}]"));           // copy only initialized bytes
            crate::strings::strcopy::emit_copy_bytes(emitter);
            emitter.instruction(&format!("ldr x0, [sp, #{owner}]"));            // retire the allocation superseded by the copy
            emitter.emit_call_label("__rt_heap_free_safe");
            emitter.instruction(&format!("ldr x9, [sp, #{replacement}]"));      // recover the surviving owner
            emitter.instruction(&format!("str x9, [sp, #{owner}]"));            // publish the replacement to the caller
        }
        Arch::X86_64 => {
            emitter.instruction(&format!("mov QWORD PTR [rsp + {replacement}], rax")); // park the new owner across copy and release
            emitter.instruction("mov rdi, rax");                                // pass the new data buffer as the copy destination
            emitter.instruction(&format!("mov rsi, QWORD PTR [rsp + {owner}]")); // load the old data pointer
            emitter.instruction(&format!("mov rdx, QWORD PTR [rsp + {length}]")); // copy only initialized bytes
            crate::strings::strcopy::emit_copy_bytes(emitter);
            emitter.instruction(&format!("mov rax, QWORD PTR [rsp + {owner}]")); // retire the allocation superseded by the copy
            emitter.emit_call_label("__rt_heap_free_safe");
            emitter.instruction(&format!("mov r9, QWORD PTR [rsp + {replacement}]")); // recover the surviving owner
            emitter.instruction(&format!("mov QWORD PTR [rsp + {owner}], r9")); // publish the replacement to the caller
        }
    }
}

/// Emits an inline owned-string allocation with the byte count supplied by the caller.
pub fn emit_allocate_owned_string(emitter: &mut impl Emitter) {
    crate::heap_alloc::emit_fresh_with_kind(emitter, crate::layout::STRING_KIND);
}

/// Returns an independent heap string with zero logical bytes in the native string registers.
pub fn emit_empty_owned_string(emitter: &mut impl Emitter) {
    let arm = emitter.arch() == Arch::AArch64;
    emitter.instruction(if arm { "mov x0, #1" } else { "mov rax, 1" });         // reserve a backing byte for the owned empty string
    emit_allocate_owned_string(emitter);
    if arm {
        emitter.instruction("mov x1, x0");                                      // return the newly owned pointer
    }
    emitter.instruction(if arm { "mov x2, #0" } else { "xor edx, edx" });       // report a zero logical length
}

/// Copies a bounded borrowed byte span into a new owned string without a libc call.
/// The length is in x11/rcx. The source is in arm_source/r8. The caller provides
/// two adjacent spill words starting at source_slot, relative to sp on AArch64
/// and below rbp on x86_64. When allow_empty is false, length must be positive.
pub fn emit_inline_owned_copy(
    emitter: &mut impl Emitter, arm_source: &str, source_slot: usize, prefix: &str, allow_empty: bool,
) {
    let length_slot = source_slot + 8;
    if emitter.arch() == Arch::AArch64 {
        let save_source = format!("str {arm_source}, [sp, #{source_slot}]");
        let save_length = format!("str x11, [sp, #{length_slot}]");
        if allow_empty {
            emitter.instruction(&save_length);                                  // preserve the logical length across allocation
            emitter.instruction(&save_source);                                  // preserve the borrowed bytes across allocation
        } else {
            emitter.instruction(&save_source);                                  // preserve the borrowed bytes across allocation
            emitter.instruction(&save_length);                                  // preserve the logical length across allocation
        }
        emitter.instruction("mov x0, x11");                                     // allocate the byte count requested by the caller
        if allow_empty {
            emitter.instruction("cmp x0, #0");                                  // check whether the byte count is zero
            emitter.instruction("csel x0, x0, xzr, ne");                        // preserve the existing empty-length sequence
            emitter.instruction("cmp x0, #0");                                  // select storage for the empty case
            emitter.instruction(&format!("b.ne {prefix}_alloc"));               // nonempty results can use their exact length
            emitter.instruction("mov x0, #1");                                  // empty owned strings still need backing storage
            emitter.label(&format!("{prefix}_alloc"));
        }
        emit_allocate_owned_string(emitter);
        emitter.instruction(&format!("ldr {arm_source}, [sp, #{source_slot}]")); // recover the source span start
        emitter.instruction(&format!("ldr x11, [sp, #{length_slot}]"));         // recover the logical byte count
        emitter.instruction("mov x6, #0");                                      // start at the first byte
        emitter.label(&format!("{prefix}_copy"));
        emitter.instruction("cmp x6, x11");                                     // stay within the borrowed span
        emitter.instruction(&format!("b.hs {prefix}_copy_done"));               // stop once every byte has been copied
        emitter.instruction(&format!("ldrb w7, [{arm_source}, x6]"));           // read the matching source byte
        emitter.instruction("strb w7, [x0, x6]");                               // initialize the matching destination byte
        emitter.instruction("add x6, x6, #1");                                  // advance the byte index
        emitter.instruction(&format!("b {prefix}_copy"));                       // continue the bounded copy
        emitter.label(&format!("{prefix}_copy_done"));
        emitter.instruction("mov x1, x0");                                      // publish the new owner in the string result
        emitter.instruction("mov x2, x11");                                     // publish the unchanged logical length
    } else {
        let save_source = format!("mov QWORD PTR [rbp - {source_slot}], r8");
        let save_length = format!("mov QWORD PTR [rbp - {length_slot}], rcx");
        if allow_empty {
            emitter.instruction(&save_length);                                  // preserve the logical length across allocation
            emitter.instruction(&save_source);                                  // preserve the borrowed bytes across allocation
        } else {
            emitter.instruction(&save_source);                                  // preserve the borrowed bytes across allocation
            emitter.instruction(&save_length);                                  // preserve the logical length across allocation
        }
        emitter.instruction("mov rax, rcx");                                    // allocate the byte count requested by the caller
        if allow_empty {
            emitter.instruction("test rax, rax");                               // select storage for the empty case
            emitter.instruction(&format!("jnz {prefix}_alloc_x86"));            // nonempty results can use their exact length
            emitter.instruction("mov rax, 1");                                  // empty owned strings still need backing storage
            emitter.label(&format!("{prefix}_alloc_x86"));
        }
        emit_allocate_owned_string(emitter);
        emitter.instruction(&format!("mov r8, QWORD PTR [rbp - {source_slot}]")); // recover the source span start
        emitter.instruction(&format!("mov r9, QWORD PTR [rbp - {length_slot}]")); // recover the logical byte count
        emitter.instruction("xor rcx, rcx");                                    // start at the first byte
        emitter.label(&format!("{prefix}_copy_x86"));
        emitter.instruction("cmp rcx, r9");                                     // stay within the borrowed span
        emitter.instruction(&format!("jae {prefix}_copy_done_x86"));            // stop once every byte has been copied
        emitter.instruction("movzx edx, BYTE PTR [r8 + rcx]");                  // read the matching source byte
        emitter.instruction("mov BYTE PTR [rax + rcx], dl");                    // initialize the matching destination byte
        emitter.instruction("inc rcx");                                         // advance the byte index
        emitter.instruction(&format!("jmp {prefix}_copy_x86"));                 // continue the bounded copy
        emitter.label(&format!("{prefix}_copy_done_x86"));
        emitter.instruction("mov rdx, r9");                                     // publish the unchanged logical length
    }
}

/// Grows a prepared concat buffer and marks the result as an independent string owner.
pub fn emit_grow_owned_string(emitter: &mut impl Emitter, x86_scratch: &str) {
    abi::emit_call_label(emitter, "__rt_concat_grow");
    crate::heap_alloc::emit_stamp_result_kind(emitter, crate::layout::STRING_KIND, x86_scratch);
}

/// Emits the direct owned-string allocation helper for the active target.
pub fn emit_str_new_owned(emitter: &mut impl Emitter) {
    if emitter.arch() == Arch::X86_64 {
        emit_str_new_owned_x86_64(emitter);
        return;
    }
    emit_str_new_owned_aarch64(emitter);
}

/// Emits `__rt_str_new_owned` for AArch64.
fn emit_str_new_owned_aarch64(emitter: &mut impl Emitter) {
    emitter.blank();
    emitter.comment("--- runtime: str_new_owned ---");
    emitter.label_global("__rt_str_new_owned");

    abi::emit_symbol_address(emitter, "x9", "_heap_max");
    emitter.instruction("ldr x9, [x9]");                                        // load the configured heap capacity as the upper bound for one result
    emitter.instruction("cmp x0, x9");                                          // is the requested byte count impossible to satisfy (unsigned, so wrapped sizes are huge)?
    emitter.instruction("b.hi __rt_str_new_owned_too_large");                   // report a PHP-style allocation overflow instead of returning truncated storage
    emitter.instruction("stp x29, x30, [sp, #-16]!");                           // preserve the frame pointer and return address across the allocator call
    emitter.instruction("mov x29, sp");                                         // establish the allocation helper frame pointer
    emit_allocate_owned_string(emitter);
    emitter.instruction("ldp x29, x30, [sp], #16");                             // restore the frame pointer and return address after the allocator call
    emitter.instruction("ret");                                                 // return the uninitialized owned payload to the caller

    emitter.label("__rt_str_new_owned_too_large");
    emitter.instruction("b __rt_alloc_overflow");                               // unconditional branch keeps the fatal trampoline cross-atom safe
}

/// Emits `__rt_str_new_owned` for Linux x86_64.
fn emit_str_new_owned_x86_64(emitter: &mut impl Emitter) {
    emitter.blank();
    emitter.comment("--- runtime: str_new_owned ---");
    emitter.label_global("__rt_str_new_owned");

    abi::emit_symbol_address(emitter, "r8", "_heap_max");
    emitter.instruction("mov r8, QWORD PTR [r8]");                              // load the configured heap capacity as the upper bound for one result
    emitter.instruction("cmp rax, r8");                                         // is the requested byte count impossible to satisfy (unsigned, so wrapped sizes are huge)?
    emitter.instruction("ja __rt_str_new_owned_too_large_x86");                 // report a PHP-style allocation overflow instead of returning truncated storage
    emitter.instruction("push rbp");                                            // preserve the caller frame pointer and realign the stack for the allocator call
    emitter.instruction("mov rbp, rsp");                                        // establish the allocation helper frame pointer
    emit_allocate_owned_string(emitter);
    emitter.instruction("pop rbp");                                             // restore the caller frame pointer after the allocator call
    emitter.instruction("ret");                                                 // return the uninitialized owned payload to the caller

    emitter.label("__rt_str_new_owned_too_large_x86");
    emitter.instruction("jmp __rt_alloc_overflow");                             // unconditional branch keeps the fatal trampoline reachable from every caller
}
