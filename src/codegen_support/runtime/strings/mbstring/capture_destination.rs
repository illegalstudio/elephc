//! Purpose:
//! Resolves native capture destinations and promotes uniquely owned indexed payloads.
//!
//! Called from:
//! - The per-entry mbregex capture-reference store before selecting its destination hash.
//!
//! Key details:
//! - Promotion updates the existing terminal Mixed cell, preserving reference identity.
//! - Shared indexed payloads remain unsupported because copying would hide writes from aliases.
//! - Conversion retains every element before releasing the old indexed owner.

use crate::codegen_support::{emit::Emitter, platform::Arch};

#[cfg(test)]
mod tests;

const NAME: &str = "__rt_mbstring_capture_destination";

/// Returns a borrowed destination hash, or zero without mutation for unsupported storage.
pub(super) fn emit(emitter: &mut Emitter) {
    let arm = emitter.target.arch == Arch::AArch64;
    emitter.label_global(NAME);
    emitter.label(&format!("{NAME}_follow"));
    if arm {
        emitter.instruction(&format!("cbz x0, {NAME}_invalid"));                // reject null while following nested reference values
        elephc_memoir::layout::emit_load_mixed_tag(emitter, "x9", "x0");
        elephc_memoir::emit_compare_value_tag(
            emitter,
            "x9",
            elephc_memoir::ValueTag::MIXED,
        );
        emitter.instruction(&format!("b.ne {NAME}_value"));                     // inspect the terminal value without copying its owner
        elephc_memoir::layout::emit_load_mixed_low(emitter, "x0", "x0");
        emitter.instruction(&format!("b {NAME}_follow"));                       // resolve nested aliases before selecting an array
    } else {
        emitter.instruction("test rax, rax");                                   // reject null while following nested reference values
        emitter.instruction(&format!("jz {NAME}_invalid"));                     // avoid dereferencing an absent current value
        elephc_memoir::layout::emit_load_mixed_tag(emitter, "r9", "rax");
        elephc_memoir::emit_compare_value_tag(
            emitter,
            "r9",
            elephc_memoir::ValueTag::MIXED,
        );
        emitter.instruction(&format!("jne {NAME}_value"));                      // inspect the terminal PHP representation
        elephc_memoir::layout::emit_load_mixed_low(emitter, "rax", "rax");
        emitter.instruction(&format!("jmp {NAME}_follow"));                     // resolve nested aliases before selecting an array
    }
    emitter.label(&format!("{NAME}_value"));
    elephc_memoir::emit_compare_value_tag(
        emitter,
        if arm { "x9" } else { "r9" },
        elephc_memoir::ValueTag::ASSOC_ARRAY,
    );
    branch(emitter, "eq", "je", "hash");
    elephc_memoir::emit_compare_value_tag(
        emitter,
        if arm { "x9" } else { "r9" },
        elephc_memoir::ValueTag::INDEXED_ARRAY,
    );
    branch(emitter, "ne", "jne", "invalid");
    elephc_memoir::values::boxed_array::emit_promote_unique_indexed_payload(
        emitter, &format!("{NAME}_failed"), &format!("{NAME}_done"),
    );
    emitter.label(&format!("{NAME}_hash"));
    elephc_memoir::layout::emit_load_mixed_low(
        emitter,
        if arm { "x0" } else { "rax" },
        if arm { "x0" } else { "rax" },
    );
    emitter.instruction("ret");                                                 // no conversion or allocation is needed for associative destinations
    emitter.label(&format!("{NAME}_invalid"));
    emitter.instruction(if arm { "mov x0, #0" } else { "xor eax, eax" });       // unsupported values remain untouched
    emitter.instruction("ret");                                                 // reject invalid storage before entering the conversion frame
}

/// Branches to a destination phase using the active target's condition mnemonic.
fn branch(emitter: &mut Emitter, arm: &str, x86: &str, label: &str) {
    let op = if emitter.target.arch == Arch::AArch64 { format!("b.{arm}") } else { x86.to_owned() };
    emitter.instruction(&format!("{op} {NAME}_{label}"));                       // preserve validation before any representation change
}
