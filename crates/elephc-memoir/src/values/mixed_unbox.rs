//! Purpose:
//! Emits the `__rt_mixed_unbox`, `__rt_mixed_unbox_null` runtime helper assembly for mixed unbox.
//! Keeps PHP array/hash storage, heap ownership, and target-specific ABI variants in one focused emitter.
//!
//! Called from:
//! - `crate::codegen_support::runtime::emitters::emit_runtime()` via `crate::codegen_support::runtime::arrays`.
//!
//! Key details:
//! - Mixed helpers use boxed tag/payload cells; tag constants and ownership rules are shared with type checking and codegen.
//! - Legacy container-shaped boxes with a null/sentinel payload unbox as canonical
//!   PHP null, so every tag-dispatch consumer receives a safe structural shape.
//! - The return triple is `(tag, payload_lo, payload_hi)` in `x0`/`x1`/`x2` on AArch64 and
//!   `rax`/`rdi`/`rdx` on x86_64. Callers read the payload register from
//!   `payload_low_result_reg()`; compiler adapters consume that Memoir-owned contract.

use crate::{Arch, Emitter};
use crate::layout::emit_branch_if_null_container;

/// Returns the low payload register of the Mixed unbox result triple.
pub const fn payload_low_result_reg(arch: Arch) -> &'static str {
    match arch {
        Arch::AArch64 => "x1",
        Arch::X86_64 => "rdi",
    }
}

/// Returns the high payload register of the Mixed unbox result triple.
pub const fn payload_high_result_reg(arch: Arch) -> &'static str {
    match arch {
        Arch::AArch64 => "x2",
        Arch::X86_64 => "rdx",
    }
}

/// Normalizes the unbox tag/low pair into the inline tagged-scalar result convention.
pub fn emit_inline_tagged_scalar_result(emitter: &mut impl Emitter) {
    match emitter.arch() {
        Arch::AArch64 => {
            emitter.instruction("mov x9, x0");
            emitter.instruction("mov x0, x1");
            emitter.instruction("mov x1, x9");
        }
        Arch::X86_64 => {
            emitter.instruction("mov r10, rax");
            emitter.instruction("mov rax, rdi");
            emitter.instruction("mov rdx, r10");
        }
    }
}

/// Unwraps a boxed Mixed cell into a concrete runtime payload triple.
///
/// Nested Mixed wrappers are peeled until a concrete tag is reached, and any
/// legacy container-shaped zero/sentinel payload is returned as canonical null.
/// Input:  x0 = boxed mixed pointer (may be null)
/// Output: x0 = runtime value tag, x1 = value_lo, x2 = value_hi
pub fn emit_mixed_unbox(emitter: &mut impl Emitter) {
    if emitter.arch() == Arch::X86_64 {
        emit_mixed_unbox_linux_x86_64(emitter);
        return;
    }

    emitter.blank();
    emitter.comment("--- runtime: mixed_unbox ---");
    emitter.label_global("__rt_mixed_unbox");

    // -- null mixed pointers behave like null payloads --
    emitter.instruction("cbz x0, __rt_mixed_unbox_null");                       // null boxed values unwrap to the null runtime tag

    // -- keep following nested mixed payloads until we reach a concrete tag --
    emitter.label("__rt_mixed_unbox_loop");
    emitter.instruction("mov x10, x0");                                         // preserve the current mixed cell pointer while inspecting its tag
    emitter.instruction("ldr x9, [x0]");                                        // x9 = boxed payload tag
    crate::emit_compare_value_tag(emitter, "x9", crate::ValueTag::MIXED);     // does this mixed box wrap another mixed value?
    emitter.instruction("b.ne __rt_mixed_unbox_done");                          // stop once the payload tag is concrete
    emitter.instruction("ldr x0, [x0, #8]");                                    // follow the nested mixed pointer stored in value_lo
    emitter.instruction("cbz x0, __rt_mixed_unbox_null");                       // null nested boxes unwrap to the null runtime tag
    emitter.instruction("b __rt_mixed_unbox_loop");                             // continue peeling nested mixed wrappers

    emitter.label("__rt_mixed_unbox_done");
    emitter.instruction("mov x0, x9");                                          // return the concrete runtime tag in x0
    emitter.instruction("ldr x1, [x10, #8]");                                   // return the concrete payload low word in x1
    emitter.instruction("ldr x2, [x10, #16]");                                  // return the concrete payload high word in x2
    crate::emit_compare_value_tag(emitter, "x0", crate::ValueTag::INDEXED_ARRAY); // only container-shaped tags can encode null in their payload pointer
    emitter.instruction("b.lt __rt_mixed_unbox_return");                        // scalar payloads preserve sentinel-colliding integer bit patterns
    crate::emit_compare_value_tag(emitter, "x0", crate::ValueTag::OBJECT);     // indexed arrays through objects are container-shaped
    emitter.instruction("b.gt __rt_mixed_unbox_return");                        // other heap tags are not null-container encodings
    emit_branch_if_null_container(emitter, "x1", "x9", "__rt_mixed_unbox_null");
    emitter.label("__rt_mixed_unbox_return");
    emitter.instruction("ret");                                                 // return the unboxed payload triple

    emitter.label("__rt_mixed_unbox_null");
    crate::emit_load_value_tag(emitter, "x0", crate::ValueTag::NULL);          // return the canonical null tag
    emitter.instruction("mov x1, #0");                                          // null has no low payload word
    emitter.instruction("mov x2, #0");                                          // null has no high payload word
    emitter.instruction("ret");                                                 // return the normalized null payload triple
}

/// x86_64 Linux variant of `emit_mixed_unbox` using System V ABI register conventions.
fn emit_mixed_unbox_linux_x86_64(emitter: &mut impl Emitter) {
    emitter.blank();
    emitter.comment("--- runtime: mixed_unbox ---");
    emitter.label_global("__rt_mixed_unbox");

    emitter.instruction("test rax, rax");                                       // null mixed pointers behave like null payloads
    emitter.instruction("je __rt_mixed_unbox_null");                            // null boxed values unwrap to the null runtime tag

    emitter.label("__rt_mixed_unbox_loop");
    emitter.instruction("mov r10, rax");                                        // preserve the current mixed cell pointer while inspecting its tag
    emitter.instruction("mov r11, QWORD PTR [rax]");                            // r11 = boxed payload tag
    crate::emit_compare_value_tag(emitter, "r11", crate::ValueTag::MIXED);    // does this mixed box wrap another mixed value?
    emitter.instruction("jne __rt_mixed_unbox_done");                           // stop once the payload tag is concrete
    emitter.instruction("mov rax, QWORD PTR [rax + 8]");                        // follow the nested mixed pointer stored in value_lo
    emitter.instruction("test rax, rax");                                       // null nested boxes unwrap to the null runtime tag
    emitter.instruction("je __rt_mixed_unbox_null");                            // normalize null nested boxes to the null runtime tag
    emitter.instruction("jmp __rt_mixed_unbox_loop");                           // continue peeling nested mixed wrappers

    emitter.label("__rt_mixed_unbox_done");
    emitter.instruction("mov rax, r11");                                        // return the concrete runtime tag in rax
    emitter.instruction("mov rdi, QWORD PTR [r10 + 8]");                        // return the concrete payload low word in rdi
    emitter.instruction("mov rdx, QWORD PTR [r10 + 16]");                       // return the concrete payload high word in rdx
    crate::emit_compare_value_tag(emitter, "rax", crate::ValueTag::INDEXED_ARRAY); // only container-shaped tags can encode null in their payload pointer
    emitter.instruction("jl __rt_mixed_unbox_return");                          // scalar payloads preserve sentinel-colliding integer bit patterns
    crate::emit_compare_value_tag(emitter, "rax", crate::ValueTag::OBJECT);    // indexed arrays through objects are container-shaped
    emitter.instruction("jg __rt_mixed_unbox_return");                          // other heap tags are not null-container encodings
    emit_branch_if_null_container(emitter, "rdi", "r11", "__rt_mixed_unbox_null");
    emitter.label("__rt_mixed_unbox_return");
    emitter.instruction("ret");                                                 // return the unboxed payload triple

    emitter.label("__rt_mixed_unbox_null");
    crate::emit_load_value_tag(emitter, "rax", crate::ValueTag::NULL);         // return the canonical null tag
    emitter.instruction("xor rdi, rdi");                                        // null has no low payload word
    emitter.instruction("xor rdx, rdx");                                        // null has no high payload word
    emitter.instruction("ret");                                                 // return the normalized null payload triple
}
