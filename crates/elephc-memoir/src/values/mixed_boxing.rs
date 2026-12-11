//! Purpose:
//! Materializes native result shapes as boxed Mixed values through one ABI contract.
//!
//! Called from:
//! - Compiler type selection after it has chosen the PHP runtime tag.
//!
//! Key details:
//! - The compiler chooses semantic tags; Memoir owns register placement and owner retirement.
//! - Dynamic containers are classified before boxing without exposing their physical shuffle.
//! - Owner preservation follows the value shape: AArch64 strings own `x1`, not integer result `x0`.

use crate::{Arch, Emitter, HeapKind, ValueTag};

/// Runtime entry that converts transient string storage into a valid owner.
pub const CLAIM_STRING_OWNER_HELPER: &str = "__rt_str_claim";

/// Runtime entry that retires a nullable owned string allocation.
pub const RETIRE_STRING_OWNER_HELPER: &str = "__rt_heap_free_safe";

/// Prepares the null tag and empty payload words for the Mixed constructor.
pub fn emit_null_arguments(emitter: &mut impl Emitter) {
    emit_null_arguments_with_payload(emitter, false);
}

/// Prepares a boxed null that preserves the native null marker in its low payload word.
pub fn emit_sentinel_null_arguments(emitter: &mut impl Emitter) {
    emit_null_arguments_with_payload(emitter, true);
}

/// Stamps the tag and high word and selects the required low-word representation.
fn emit_null_arguments_with_payload(emitter: &mut impl Emitter, native_sentinel: bool) {
    match emitter.arch() {
        Arch::AArch64 => {
            crate::emit_load_value_tag(emitter, "x0", ValueTag::NULL);
            if native_sentinel {
                crate::values::scalar_storage::emit_load_null_sentinel(emitter, "x1");
            } else {
                emitter.instruction("mov x1, xzr");                             // clear the low payload word
            }
            emitter.instruction("mov x2, xzr");                                 // clear the high payload word
        }
        Arch::X86_64 => {
            crate::emit_load_value_tag(emitter, "eax", ValueTag::NULL);
            if native_sentinel {
                crate::values::scalar_storage::emit_load_null_sentinel(emitter, "rdi");
            } else {
                emitter.instruction("xor edi, edi");                            // clear the low payload word
            }
            emitter.instruction("xor esi, esi");                                // clear the high payload word
        }
    }
}

/// Materializes an owned Mixed null result.
pub fn emit_null(emitter: &mut impl Emitter) {
    emit_null_arguments(emitter);
    emitter.emit_call_label("__rt_mixed_from_value");
}

/// Returns an owned Mixed null from a leaf runtime path by tail-calling its constructor.
pub fn emit_tail_null(emitter: &mut impl Emitter) {
    emit_null_arguments(emitter);
    emitter.emit_jump("__rt_mixed_from_value");
}

/// Boxes a caller-supplied runtime tag and two payload words.
pub fn emit_payload(
    emitter: &mut impl Emitter,
    value_tag: &str,
    value_low: &str,
    value_high: &str,
) {
    match emitter.arch() {
        Arch::AArch64 => {
            emitter.instruction(&format!("mov x0, {value_tag}"));
            emitter.instruction(&format!("mov x1, {value_low}"));
            emitter.instruction(&format!("mov x2, {value_high}"));
        }
        Arch::X86_64 => {
            emitter.instruction(&format!("mov rax, {value_tag}"));
            emitter.instruction(&format!("mov rdi, {value_low}"));
            emitter.instruction(&format!("mov rsi, {value_high}"));
        }
    }
    emitter.emit_call_label("__rt_mixed_from_value");
}

/// Boxes the inline tagged-scalar result pair.
pub fn emit_tagged_scalar(emitter: &mut impl Emitter) {
    match emitter.arch() {
        Arch::AArch64 => {
            emitter.instruction("mov x9, x0");
            emitter.instruction("mov x0, x1");
            emitter.instruction("mov x1, x9");
            emitter.instruction("mov x2, xzr");
        }
        Arch::X86_64 => {
            emitter.instruction("mov rdi, rax");
            emitter.instruction("mov rax, rdx");
            emitter.instruction("xor rsi, rsi");
        }
    }
    emitter.emit_call_label("__rt_mixed_from_value");
}

/// Boxes a one-word scalar result under a compiler-selected static tag.
pub fn emit_scalar(emitter: &mut impl Emitter, tag: ValueTag) {
    match emitter.arch() {
        Arch::AArch64 => {
            emitter.instruction("mov x1, x0");
            emitter.instruction("mov x2, xzr");
            crate::emit_load_value_tag(emitter, "x0", tag);
        }
        Arch::X86_64 => {
            emitter.instruction("mov rdi, rax");
            emitter.instruction("xor rsi, rsi");
            crate::emit_load_value_tag(emitter, "rax", tag);
        }
    }
    emitter.emit_call_label("__rt_mixed_from_value");
}

/// Boxes the current floating-point result.
pub fn emit_float(emitter: &mut impl Emitter) {
    match emitter.arch() {
        Arch::AArch64 => {
            emitter.instruction("fmov x1, d0");
            emitter.instruction("mov x2, xzr");
            crate::emit_load_value_tag(emitter, "x0", ValueTag::FLOAT);
        }
        Arch::X86_64 => {
            emitter.instruction("movq rdi, xmm0");
            emitter.instruction("xor rsi, rsi");
            crate::emit_load_value_tag(emitter, "rax", ValueTag::FLOAT);
        }
    }
    emitter.emit_call_label("__rt_mixed_from_value");
}

/// Boxes the canonical string-result pair, persisting its bytes through the runtime helper.
pub fn emit_string(emitter: &mut impl Emitter) {
    match emitter.arch() {
        Arch::AArch64 => crate::emit_load_value_tag(emitter, "x0", ValueTag::STRING),
        Arch::X86_64 => {
            emitter.instruction("mov rdi, rax");
            emitter.instruction("mov rsi, rdx");
            crate::emit_load_value_tag(emitter, "rax", ValueTag::STRING);
        }
    }
    emitter.emit_call_label("__rt_mixed_from_value");
}

/// Boxes one pointer-shaped result under a compiler-selected runtime tag.
pub fn emit_pointer(emitter: &mut impl Emitter, tag: ValueTag) {
    emit_scalar(emitter, tag);
}

/// Boxes a nullable raw pointer as PHP null or an integer-like address.
pub fn emit_nullable_pointer(emitter: &mut impl Emitter) {
    emit_nullable_word(emitter, ValueTag::INT);
}

/// Boxes a borrowed object as a retained object or PHP null when the pointer is zero.
pub fn emit_nullable_object(emitter: &mut impl Emitter) {
    emit_nullable_word(emitter, ValueTag::OBJECT);
}

/// Chooses a runtime tag for a known zero-or-live native result before boxing it.
fn emit_nullable_word(emitter: &mut impl Emitter, live_tag: ValueTag) {
    match emitter.arch() {
        Arch::AArch64 => {
            emitter.instruction("mov x1, x0");                                  // pass the native word as the low payload
            emitter.instruction("mov x2, xzr");                                 // clear the unused high payload word
            emitter.instruction("cmp x1, #0");                                  // test whether the word represents PHP null
            crate::emit_load_value_tag(emitter, "x9", ValueTag::NULL);
            crate::emit_load_value_tag(emitter, "x10", live_tag);
            emitter.instruction("csel x0, x9, x10, eq");                        // choose the null tag only for zero
        }
        Arch::X86_64 => {
            emitter.instruction("mov rdi, rax");                                // pass the native word as the low payload
            emitter.instruction("xor rsi, rsi");                                // clear the unused high payload word
            crate::emit_load_value_tag(emitter, "rax", live_tag);
            crate::emit_load_value_tag(emitter, "r11", ValueTag::NULL);
            emitter.instruction("test rdi, rdi");                               // test whether the word represents PHP null
            emitter.instruction("cmovz rax, r11");                              // choose the null tag only for zero
        }
    }
    emitter.emit_call_label("__rt_mixed_from_value");
}

/// Boxes an array, hash or iterable after classifying its physical heap kind.
pub fn emit_dynamic_container(emitter: &mut impl Emitter, maximum_kind: HeapKind) {
    let result = emitter.int_result_reg();
    emitter.emit_push_reg(result);
    emitter.emit_call_label("__rt_heap_kind");
    match emitter.arch() {
        Arch::AArch64 => {
            emitter.instruction("mov x9, x0");
            crate::heap_kind::emit_iterable_value_tag(emitter, "x9", "x0", "x10", maximum_kind);
            emitter.emit_pop_reg("x1");
            emitter.instruction("mov x2, xzr");
        }
        Arch::X86_64 => {
            emitter.instruction("mov r10, rax");
            crate::heap_kind::emit_iterable_value_tag(emitter, "r10", "rax", "r11", maximum_kind);
            emitter.emit_pop_reg("rdi");
            emitter.instruction("xor rsi, rsi");
        }
    }
    emitter.emit_call_label("__rt_mixed_from_value");
}

/// Boxes the current owner, then retires the original while preserving the new Mixed box.
pub fn emit_box_then_retire_original<E: Emitter>(
    emitter: &mut E,
    box_value: impl FnOnce(&mut E),
    retire_original: impl FnOnce(&mut E),
) {
    let result = emitter.int_result_reg();
    emit_box_then_retire_register(emitter, result, box_value, retire_original);
}

/// Boxes a value while preserving and retiring the owner held in `owner`.
fn emit_box_then_retire_register<E: Emitter>(
    emitter: &mut E,
    owner: &str,
    box_value: impl FnOnce(&mut E),
    retire_original: impl FnOnce(&mut E),
) {
    let result = emitter.int_result_reg();
    emitter.emit_push_reg(owner);
    box_value(emitter);
    emitter.emit_push_reg(result);
    emitter.emit_load_temporary_stack_slot(result, 16);
    retire_original(emitter);
    emitter.emit_pop_reg(result);
    emitter.emit_release_temporary_stack(16);
}

/// Claims a transient string, boxes a persistent copy, then retires the claimed owner.
pub fn emit_claimed_string_box_then_retire<E: Emitter>(
    emitter: &mut E,
    box_value: impl FnOnce(&mut E),
) {
    emitter.emit_call_label(CLAIM_STRING_OWNER_HELPER);
    let (pointer, _) = emitter.string_result_regs();
    emit_box_then_retire_register(
        emitter,
        pointer,
        box_value,
        |emitter| emitter.emit_call_label(RETIRE_STRING_OWNER_HELPER),
    );
}
