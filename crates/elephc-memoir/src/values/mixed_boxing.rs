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

use crate::{Arch, Emitter, FrameOffset, HeapKind, ValueTag};

const CONSTRUCTOR: &str = "__rt_mixed_from_value";

/// Runtime entry that converts transient string storage into a valid owner.
pub const CLAIM_STRING_OWNER_HELPER: &str = "__rt_str_claim";

/// Runtime entry that retires a nullable owned string allocation.
pub const RETIRE_STRING_OWNER_HELPER: &str = "__rt_heap_free_safe";

/// Selects the existing x86-64 tag instruction encoding. Both widths zero-extend a value tag.
#[derive(Clone, Copy)]
pub enum TagWidth {
    /// Writes the tag through the full result register.
    Word64,
    /// Writes the tag through the low 32 bits of the result register.
    Word32,
}

/// Selects how an unused payload word is cleared in the existing assembly.
#[derive(Clone, Copy)]
pub enum ZeroEncoding {
    /// Copies the zero register on AArch64 or uses a zeroing XOR on x86-64.
    Register,
    /// Loads an immediate zero into the high word.
    Immediate,
}

/// A borrowed payload's destination registers in the retaining constructor ABI.
pub struct PayloadRegisters {
    /// Low word, such as a string pointer or the complete payload of a scalar.
    pub low: &'static str,
    /// High word, such as a string length or resource kind.
    pub high: &'static str,
}

/// Returns the physical argument register pair for the active architecture.
pub fn payload_registers(emitter: &impl Emitter) -> PayloadRegisters {
    match emitter.arch() {
        Arch::AArch64 => PayloadRegisters { low: "x1", high: "x2" },
        Arch::X86_64 => PayloadRegisters { low: "rdi", high: "rsi" },
    }
}

/// Materializes an independent box from the already prepared tag and payload words.
pub fn emit_prepared(emitter: &mut impl Emitter) {
    emitter.emit_call_label(CONSTRUCTOR);
}

/// Acquires a prepared payload as one owned Mixed cell, reusing an existing box when present.
pub fn emit_acquire_prepared(emitter: &mut impl Emitter, box_value: &str, ready: &str) {
    let result = emitter.int_result_reg();
    crate::emit_compare_value_tag(emitter, result, ValueTag::MIXED);
    match emitter.arch() {
        Arch::AArch64 => emitter.instruction(&format!("b.ne {box_value}")),     // raw values require a new box
        Arch::X86_64 => emitter.instruction(&format!("jne {box_value}")),       // raw values require a new box
    }
    emitter.emit_reg_move(result, payload_registers(emitter).low);
    emitter.emit_call_label("__rt_incref");
    emitter.emit_jump(ready);
    emitter.label(box_value);
    emit_prepared(emitter);
}

/// Returns an independent box from the already prepared constructor arguments.
pub fn emit_tail_prepared(emitter: &mut impl Emitter) {
    emitter.emit_jump(CONSTRUCTOR);
}

/// Loads the semantic tag after the payload words have been prepared.
fn emit_tag(emitter: &mut impl Emitter, tag: ValueTag, width: TagWidth) {
    let register = match (emitter.arch(), width) {
        (Arch::X86_64, TagWidth::Word32) => "eax",
        _ => emitter.int_result_reg(),
    };
    crate::emit_load_value_tag(emitter, register, tag);
}

/// Boxes two prepared payload words under a semantic tag selected by the caller.
pub fn emit_tagged(emitter: &mut impl Emitter, tag: ValueTag, width: TagWidth) {
    emit_tag(emitter, tag, width);
    emit_prepared(emitter);
}

/// Boxes prepared payload words and returns the box directly to the caller's caller.
pub fn emit_tail_tagged(emitter: &mut impl Emitter, tag: ValueTag, width: TagWidth) {
    emit_tag(emitter, tag, width);
    emit_tail_prepared(emitter);
}

/// Boxes a staged low word whose PHP type has no high payload.
pub fn emit_low_payload(
    emitter: &mut impl Emitter, tag: ValueTag, width: TagWidth, zero: ZeroEncoding,
) {
    emit_tag(emitter, tag, width);
    emit_clear_high(emitter, width, zero);
    emit_prepared(emitter);
}

/// Tail-calls the retaining constructor for a staged low word with no high payload.
pub fn emit_tail_low_payload(
    emitter: &mut impl Emitter, tag: ValueTag, width: TagWidth, zero: ZeroEncoding,
) {
    emit_tag(emitter, tag, width);
    emit_clear_high(emitter, width, zero);
    emit_tail_prepared(emitter);
}

/// Initializes the unused high word before the retaining constructor reads it.
fn emit_clear_high(emitter: &mut impl Emitter, width: TagWidth, zero: ZeroEncoding) {
    match (emitter.arch(), zero) {
        (Arch::AArch64, ZeroEncoding::Register) => emitter.instruction("mov x2, xzr"),
        (Arch::X86_64, ZeroEncoding::Register) => emit_clear_scalar_high(emitter, width),
        (_, ZeroEncoding::Immediate) => {
            let high = payload_registers(emitter).high;
            emitter.emit_load_int_immediate(high, 0);
        }
    }
}

/// Persists a borrowed string stored in two native frame slots.
pub fn emit_string_from_frame(emitter: &mut impl Emitter, pointer: FrameOffset, length: FrameOffset) {
    let PayloadRegisters { low, high } = payload_registers(emitter);
    emitter.load_at_offset(low, pointer.bytes());
    emitter.load_at_offset(high, length.bytes());
    emit_tagged(emitter, ValueTag::STRING, TagWidth::Word64);
}

/// Boxes PHP false using the immediate zero form on AArch64.
pub fn emit_false(emitter: &mut impl Emitter, width: TagWidth) {
    match emitter.arch() {
        Arch::AArch64 => {
            emitter.instruction("mov x1, #0");                                  // false has a zero low word
            emitter.instruction("mov x2, #0");                                  // booleans have no high word
        }
        Arch::X86_64 => {
            emitter.instruction("xor edi, edi");                                // false has a zero low word
            emitter.instruction("xor esi, esi");                                // booleans have no high word
        }
    }
    emit_tagged(emitter, ValueTag::BOOL, width);
}

/// A scalar value made available by a native assembly template.
pub enum TemplateScalar {
    /// An integer saved in a stack slot on AArch64 or a frame slot on x86-64.
    StagedInt(usize),
    /// A tag with a zero low and high word.
    Empty(ValueTag),
}

/// Formats the retaining constructor ABI for inclusion in a native assembly template.
pub fn render_template_scalar(arch: Arch, value: TemplateScalar) -> String {
    match (arch, value) {
        (Arch::AArch64, TemplateScalar::StagedInt(slot)) => format!(
            "    mov x0, #{}\n    ldr x1, [sp, #{slot}]\n    mov x2, #0\n    bl {CONSTRUCTOR}",
            ValueTag::INT,
        ),
        (Arch::AArch64, TemplateScalar::Empty(tag)) => format!(
            "    mov x0, #{tag}\n    mov x1, #0\n    mov x2, #0\n    bl {CONSTRUCTOR}",
        ),
        (Arch::X86_64, TemplateScalar::StagedInt(slot)) => format!(
            "    xor eax, eax\n    mov rdi, QWORD PTR [rbp - {slot}]\n    xor esi, esi\n    call {CONSTRUCTOR}",
        ),
        (Arch::X86_64, TemplateScalar::Empty(tag)) => format!(
            "    mov rax, {tag}\n    xor edi, edi\n    xor esi, esi\n    call {CONSTRUCTOR}",
        ),
    }
}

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
    emit_prepared(emitter);
}

/// Returns an owned Mixed null from a leaf runtime path by tail-calling its constructor.
pub fn emit_tail_null(emitter: &mut impl Emitter) {
    emit_null_arguments(emitter);
    emit_tail_prepared(emitter);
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
    emit_scalar_with_width(emitter, tag, TagWidth::Word64);
}

/// Boxes the one-word native result while preserving the existing x86-64 tag and clear encoding.
pub fn emit_scalar_with_width(emitter: &mut impl Emitter, tag: ValueTag, width: TagWidth) {
    match emitter.arch() {
        Arch::AArch64 => {
            emitter.instruction("mov x1, x0");
            emitter.instruction("mov x2, xzr");
        }
        Arch::X86_64 => {
            emitter.instruction("mov rdi, rax");
            emit_clear_scalar_high(emitter, width);
        }
    }
    emit_tagged(emitter, tag, width);
}

/// Boxes the current floating-point result.
pub fn emit_float(emitter: &mut impl Emitter) {
    emit_float_with_width(emitter, TagWidth::Word64);
}

/// Boxes the floating-point result while preserving the existing x86-64 tag and clear encoding.
pub fn emit_float_with_width(emitter: &mut impl Emitter, width: TagWidth) {
    match emitter.arch() {
        Arch::AArch64 => {
            emitter.instruction("fmov x1, d0");
            emitter.instruction("mov x2, xzr");
        }
        Arch::X86_64 => {
            emitter.instruction("movq rdi, xmm0");
            emit_clear_scalar_high(emitter, width);
        }
    }
    emit_tagged(emitter, ValueTag::FLOAT, width);
}

/// Clears the x86-64 scalar high word using the caller's established instruction width.
fn emit_clear_scalar_high(emitter: &mut impl Emitter, width: TagWidth) {
    match width {
        TagWidth::Word32 => emitter.instruction("xor esi, esi"),
        TagWidth::Word64 => emitter.instruction("xor rsi, rsi"),
    }
}

/// Boxes the canonical string-result pair, persisting its bytes through the runtime helper.
pub fn emit_string(emitter: &mut impl Emitter) {
    emit_string_with_width(emitter, TagWidth::Word64);
}

/// Persists the canonical string-result pair, preserving the existing x86-64 tag encoding.
pub fn emit_string_with_width(emitter: &mut impl Emitter, width: TagWidth) {
    if emitter.arch() == Arch::X86_64 {
        emitter.instruction("mov rdi, rax");
        emitter.instruction("mov rsi, rdx");
    }
    emit_tagged(emitter, ValueTag::STRING, width);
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

/// Boxes an already-staged container and retires the raw owner without changing the stack shape.
pub fn emit_box_then_retire_frame_container<E: Emitter>(
    emitter: &mut E,
    owner_slot: usize,
    result_slot: usize,
    box_value: impl FnOnce(&mut E),
) {
    use crate::{cleanup::NativeOwnerRelease, frame_owners};

    box_value(emitter);
    let result = emitter.int_result_reg();
    frame_owners::emit_store_runtime_slot(emitter, result, result_slot);
    frame_owners::emit_retire_runtime_slot(emitter, owner_slot, NativeOwnerRelease::Dynamic);
    frame_owners::emit_load_runtime_slot(emitter, result, result_slot);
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

/// Retires a stacked string pair only when boxing did not adopt its allocation.
/// The result is a Mixed box, and the original pointer and length occupy the top two stack words.
pub fn emit_retire_unadopted_stacked_string(emitter: &mut impl Emitter, adopted: &str) {
    let result = emitter.int_result_reg();
    let saved_pointer = match emitter.arch() {
        Arch::AArch64 => "x9",
        Arch::X86_64 => "r9",
    };
    emitter.emit_push_reg(result);
    crate::layout::emit_load_mixed_low(emitter, saved_pointer, result);
    emitter.emit_load_temporary_stack_slot(result, 16);
    match emitter.arch() {
        Arch::AArch64 => {
            emitter.instruction("cmp x0, x9");                                 // compare original and published allocation
            emitter.instruction(&format!("b.eq {adopted}"));                    // preserve an allocation the box adopted
        }
        Arch::X86_64 => {
            emitter.instruction("cmp rax, r9");                                // compare original and published allocation
            emitter.instruction(&format!("je {adopted}"));                      // preserve an allocation the box adopted
        }
    }
    emitter.emit_call_label(RETIRE_STRING_OWNER_HELPER);
    emitter.label(adopted);
    emitter.emit_pop_reg(result);
    emitter.emit_release_temporary_stack(16);
}
