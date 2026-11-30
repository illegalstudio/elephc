//! Purpose:
//! Owns the physical two-word scalar, pointer-word, and in-band null storage protocols.
//!
//! Called from:
//! - Compiler emitters that materialize or inspect unboxed nullable scalar storage.
//! - Container walkers that normalize raw nullable pointer words before PHP dispatch.
//!
//! Key details:
//! - PHP type selection remains compiler-owned; this module owns only physical encodings.
//! - Tagged scalar tags reuse the canonical boxed-value ABI identities.

use crate::{Arch, AssemblyEmitter, TargetAbi, ValueTag};

/// Runtime tag carried by a tagged scalar holding a PHP integer.
pub const TAGGED_SCALAR_TAG_INT: ValueTag = ValueTag::INT;

/// Runtime tag carried by a tagged scalar holding PHP null.
pub const TAGGED_SCALAR_TAG_NULL: ValueTag = ValueTag::NULL;

/// Materializes the legacy in-band PHP null marker in an arbitrary integer register.
pub fn emit_load_null_sentinel(
    emitter: &mut (impl AssemblyEmitter + TargetAbi),
    destination: &str,
) {
    emitter.emit_load_int_immediate(destination, crate::layout::NULL_SENTINEL);
}

/// Returns the second result register that carries a tagged scalar's runtime tag.
pub fn tagged_scalar_tag_reg(emitter: &impl TargetAbi) -> &'static str {
    match emitter.arch() {
        Arch::AArch64 => "x1",
        Arch::X86_64 => "rdx",
    }
}

/// Materializes PHP null as the canonical tagged scalar pair.
pub fn emit_tagged_scalar_null(emitter: &mut (impl AssemblyEmitter + TargetAbi)) {
    let result = emitter.int_result_reg();
    emit_load_null_sentinel(emitter, result);
    let tag = tagged_scalar_tag_reg(emitter);
    crate::emit_load_value_tag(emitter, tag, ValueTag::NULL);
}

/// Marks the integer result payload as a non-null tagged scalar.
pub fn emit_tagged_scalar_from_int_result(
    emitter: &mut (impl AssemblyEmitter + TargetAbi),
) {
    let tag = tagged_scalar_tag_reg(emitter);
    crate::emit_load_value_tag(emitter, tag, ValueTag::INT);
}

/// Normalizes a raw nullable pointer-container tag to the represented PHP int or null tag.
pub fn emit_normalize_pointer_word_tag(
    emitter: &mut (impl AssemblyEmitter + TargetAbi),
    tag: &str,
    low: &str,
    scratch: &str,
    done: &str,
) {
    crate::emit_compare_array_value_type(emitter, tag, crate::ArrayValueType::POINTER_WORD);
    match emitter.arch() {
        Arch::AArch64 => {
            emitter.instruction(&format!("b.ne {done}"));                      // preserve every ordinary runtime tag
            crate::emit_load_value_tag(emitter, scratch, ValueTag::NULL);
            emitter.instruction(&format!("cmp {low}, #0"));                    // distinguish the null pointer word from an address
            emitter.instruction(&format!("csel {tag}, {scratch}, xzr, eq"));   // map zero to null and an address to integer
        }
        Arch::X86_64 => {
            emitter.instruction(&format!("jne {done}"));                       // preserve every ordinary runtime tag
            crate::emit_load_value_tag(emitter, tag, ValueTag::INT);
            crate::emit_load_value_tag(emitter, scratch, ValueTag::NULL);
            emitter.instruction(&format!("test {low}, {low}"));                // distinguish the null pointer word from an address
            emitter.instruction(&format!("cmovz {tag}, {scratch}"));           // map zero to the canonical null tag
        }
    }
    emitter.label(done);
}

/// Folds the in-band null sentinel into a zero container pointer.
pub fn emit_normalize_null_container_to_zero(
    emitter: &mut (impl AssemblyEmitter + TargetAbi),
    value: &str,
    scratch: &str,
) {
    emit_load_null_sentinel(emitter, scratch);
    match emitter.arch() {
        Arch::AArch64 => {
            emitter.instruction(&format!("cmp {value}, {scratch}"));            // test the physical in-band null marker
            emitter.instruction(&format!("csel {value}, xzr, {value}, eq"));   // normalize only the sentinel representation
        }
        Arch::X86_64 => {
            emitter.instruction(&format!("cmp {value}, {scratch}"));            // test the physical in-band null marker
            emitter.instruction(&format!("mov {scratch}, 0"));                 // prepare the canonical null container pointer
            emitter.instruction(&format!("cmove {value}, {scratch}"));         // normalize only the sentinel representation
        }
    }
}

/// Branches when the tagged scalar in the result pair carries the canonical null tag.
pub fn emit_branch_if_tagged_scalar_null(
    emitter: &mut (impl AssemblyEmitter + TargetAbi),
    label: &str,
) {
    let tag = tagged_scalar_tag_reg(emitter);
    crate::emit_compare_value_tag(emitter, tag, ValueTag::NULL);
    match emitter.arch() {
        Arch::AArch64 => emitter.instruction(&format!("b.eq {label}")),
        Arch::X86_64 => emitter.instruction(&format!("je {label}")),
    }
}

/// Narrows a tagged scalar to an integer, coercing its physical null representation to zero.
pub fn emit_tagged_scalar_to_int_null_as_zero(
    emitter: &mut (impl AssemblyEmitter + TargetAbi),
) {
    let tag = tagged_scalar_tag_reg(emitter);
    match emitter.arch() {
        Arch::AArch64 => {
            crate::emit_compare_value_tag(emitter, tag, ValueTag::NULL);
            emitter.instruction("csel x0, xzr, x0, eq");                       // PHP casts the null payload to integer zero
        }
        Arch::X86_64 => {
            emitter.instruction("xor r11, r11");                              // prepare the integer zero replacement
            crate::emit_compare_value_tag(emitter, tag, ValueTag::NULL);
            emitter.instruction("cmove rax, r11");                            // replace only the null payload
        }
    }
}

/// Materializes the in-band null marker in the floating-point result register.
pub fn emit_float_null_sentinel(emitter: &mut (impl AssemblyEmitter + TargetAbi)) {
    let scratch = emitter.secondary_scratch_reg();
    emit_load_null_sentinel(emitter, scratch);
    match emitter.arch() {
        Arch::AArch64 => emitter.instruction(&format!("fmov d0, {scratch}")),  // reinterpret the null marker as a quiet NaN payload
        Arch::X86_64 => emitter.instruction(&format!("movq xmm0, {scratch}")), // reinterpret the null marker as a quiet NaN payload
    }
}

/// Copies the float result bits into the integer result register for exact sentinel testing.
pub fn emit_float_result_bits_to_int_result(
    emitter: &mut (impl AssemblyEmitter + TargetAbi),
) {
    match emitter.arch() {
        Arch::AArch64 => emitter.instruction("fmov x0, d0"),                   // expose the complete floating-point bit pattern
        Arch::X86_64 => emitter.instruction("movq rax, xmm0"),                 // expose the complete floating-point bit pattern
    }
}
