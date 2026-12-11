//! Purpose:
//! Emits the `__rt_heap_kind`, `__rt_heap_kind_zero` runtime helper assembly for heap kind.
//! Keeps PHP array/hash storage, heap ownership, and target-specific ABI variants in one focused emitter.
//!
//! Called from:
//! - `elephc::codegen_support::runtime::emitters::emit_runtime()` via `elephc::codegen_support::runtime::arrays`.
//!
//! Key details:
//! - Heap helpers own allocator metadata, debug accounting, and free-list invariants used by all refcounted runtime values.

use crate::{Arch, Emitter, HeapKind};

/// Loads one canonical managed-heap kind into a target integer register.
pub fn emit_load_kind(emitter: &mut impl Emitter, destination: &str, kind: HeapKind) {
    emitter.emit_load_int_immediate(destination, i64::from(kind.raw()));
}

/// Compares a target integer register with one canonical managed-heap kind.
pub fn emit_compare_kind(
    emitter: &mut (impl crate::AssemblyEmitter + crate::TargetAbi),
    register: &str,
    kind: HeapKind,
) {
    match emitter.arch() {
        Arch::AArch64 => {
            emitter.instruction(&format!("cmp {register}, #{kind}"));           // compare the managed storage identity
        }
        Arch::X86_64 => {
            emitter.instruction(&format!("cmp {register}, {kind}"));            // compare the managed storage identity
        }
    }
}

/// Loads the packed metadata word of a known-live native allocation.
pub fn emit_load_metadata(emitter: &mut impl Emitter, destination: &str, payload: &str) {
    match emitter.arch() {
        Arch::AArch64 => emitter.instruction(&format!("ldr {destination}, [{payload}, #-8]")), // read the native metadata word
        Arch::X86_64 => emitter.instruction(&format!("mov {destination}, QWORD PTR [{payload} - 8]")), // read the native metadata word
    }
}

/// Extracts the low allocation-kind byte from an already loaded metadata word.
pub fn emit_extract_kind_byte(
    emitter: &mut impl Emitter,
    destination: &str,
    metadata: &str,
) {
    match emitter.arch() {
        Arch::AArch64 => {
            emitter.instruction(&format!("and {destination}, {metadata}, #0xff")); // discard adjacent value-type and ownership fields
        }
        Arch::X86_64 => {
            if destination != metadata {
                emitter.instruction(&format!("mov {destination}, {metadata}")); // preserve the complete metadata word in its source register
            }
            emitter.instruction(&format!("and {destination}, 0xff"));          // discard adjacent value-type and ownership fields
        }
    }
}

/// Loads the low allocation-kind byte without interpreting any adjacent flags.
pub fn emit_load_kind_byte(emitter: &mut impl Emitter, destination: &str, payload: &str) {
    match emitter.arch() {
        Arch::AArch64 => {
            let destination = aarch64_byte_destination(destination);
            emitter.instruction(&format!("ldurb {destination}, [{payload}, #-8]")); // the low byte is the native allocation kind
        }
        Arch::X86_64 => emitter.instruction(&format!("movzx {destination}, BYTE PTR [{payload} - 8]")), // zero-extend the native allocation kind
    }
}

/// Returns the 32-bit AArch64 alias required by byte-load instructions.
fn aarch64_byte_destination(register: &str) -> String {
    if register.starts_with('w') {
        return register.to_owned();
    }
    format!("w{}", register.strip_prefix('x').expect("integer ARM register"))
}

/// Compares a known-live x86-64 payload's allocation kind in place.
pub fn emit_compare_kind_x86_64(emitter: &mut impl Emitter, payload: &str, kind: HeapKind) {
    emitter.instruction(&format!("cmp BYTE PTR [{payload} - 8], {kind}"));     // test only the low allocation-kind byte
}

/// Stores one canonical managed-heap kind in a payload's uniform header.
pub fn emit_store_kind(
    emitter: &mut (impl crate::AssemblyEmitter + crate::TargetAbi),
    payload: &str,
    kind: HeapKind,
    scratch: &str,
) {
    match emitter.arch() {
        Arch::AArch64 => {
            emitter.emit_load_int_immediate(scratch, i64::from(kind.raw()));
            emitter.instruction(&format!("str {scratch}, [{payload}, #-8]"));  // publish the canonical managed allocation kind
        }
        Arch::X86_64 => {
            let word = crate::layout::x86_64_heap_kind_word(kind.raw());
            emitter.emit_load_int_immediate(scratch, word as i64);
            emitter.instruction(&format!("mov QWORD PTR [{payload} - 8], {scratch}")); // publish the kind with the heap ownership marker
        }
    }
}

/// Maps a concrete iterable heap kind to its canonical PHP value tag, or to null for no match.
///
/// Indexed arrays, hashes and objects occupy aligned consecutive ranges in both physical domains.
pub fn emit_iterable_value_tag(
    emitter: &mut impl Emitter,
    kind: &str,
    tag: &str,
    scratch: &str,
    maximum_kind: HeapKind,
) {
    let kind_first = crate::layout::ARRAY_KIND.raw();
    let kind_last = maximum_kind.raw();
    let tag_first = crate::ValueTag::INDEXED_ARRAY.raw();
    let offset = u32::from(tag_first) - kind_first;
    let normalized_max = kind_last - kind_first;
    match emitter.arch() {
        Arch::AArch64 => {
            emitter.instruction(&format!("add {tag}, {kind}, #{offset}"));      // align the heap-kind range with canonical PHP value tags
            emitter.instruction(&format!("sub {scratch}, {kind}, #{kind_first}")); // normalize the concrete iterable range
            emitter.instruction(&format!("cmp {scratch}, #{normalized_max}")); // accept indexed arrays, hashes and objects only
            crate::emit_load_value_tag(emitter, scratch, crate::ValueTag::NULL);
            emitter.instruction(&format!("csel {tag}, {tag}, {scratch}, ls")); // replace unsupported or absent heap kinds with PHP null
        }
        Arch::X86_64 => {
            emitter.instruction(&format!("lea {tag}, [{kind} + {offset}]"));    // align the heap-kind range with canonical PHP value tags
            emitter.instruction(&format!("sub {kind}, {kind_first}"));         // normalize the concrete iterable range
            emitter.instruction(&format!("cmp {kind}, {normalized_max}"));     // accept indexed arrays, hashes and objects only
            crate::emit_load_value_tag(emitter, scratch, crate::ValueTag::NULL);
            emitter.instruction(&format!("cmova {tag}, {scratch}"));           // replace unsupported or absent heap kinds with PHP null
        }
    }
}

/// Emits the `__rt_heap_kind` runtime helper.
///
/// Returns the uniform heap kind tag for a heap-backed value by probing the
/// in-header kind word and validating the heap ownership marker.
///
/// ## Inputs
/// - `x0` / `rax`: heap user pointer (pointer into the managed heap)
///
/// ## Outputs
/// - `x0` / `eax`: kind tag (0 = not heap-backed, 1..255 = PHP array/hash kind)
///
/// ## Behavior
/// - Null pointers → returns 0 immediately.
/// - Pointers below the managed heap base → returns 0 (covers scalar integers and static data).
/// - Pointers at or beyond the heap extent → returns 0.
/// - On x86_64: validates the high-word ownership marker (`X86_64_HEAP_MAGIC_HI32`) before returning the kind.
///   Foreign or freed pointers report kind 0.
/// - On ARM64: validates the heap range via `_heap_buf` / `_heap_off` symbols, loads kind word,
///   and masks to low byte.
///
/// ## ABI constraints
/// - Caller-saved registers used for transient heap address calculations.
/// - Result returned in the standard integer register (`x0` / `eax`).
pub fn emit_heap_kind(emitter: &mut impl Emitter) {
    if emitter.arch() == Arch::X86_64 {
        emitter.blank();
        emitter.comment("--- runtime: heap_kind ---");
        emitter.label_global("__rt_heap_kind");

        emitter.instruction("test rax, rax");                                   // null pointers have no heap kind
        emitter.instruction("jz __rt_heap_kind_zero");                          // return heap kind 0 for null pointers
        crate::abi::emit_symbol_address(emitter, "rcx", "_heap_buf");
        emitter.instruction("cmp rax, rcx");                                    // reject values below the managed x86_64 heap before probing metadata
        emitter.instruction("jb __rt_heap_kind_zero");                          // scalar integers and static data below the heap report kind 0
        crate::abi::emit_symbol_address(emitter, "rdx", "_heap_off");
        emitter.instruction("mov rdx, QWORD PTR [rdx]");                        // load the current x86_64 heap bump extent
        emitter.instruction("add rdx, rcx");                                    // compute the managed heap end address
        emitter.instruction("cmp rax, rdx");                                    // is the candidate pointer outside the live heap window?
        emitter.instruction("jae __rt_heap_kind_zero");                         // non-heap values above the managed heap report kind 0
        emitter.instruction("mov rcx, QWORD PTR [rax - 8]");                    // load the stamped x86_64 heap kind word from the uniform header
        emitter.instruction("mov rdx, rcx");                                    // preserve the low-byte heap kind before validating the ownership marker
        emitter.instruction("shr rcx, 32");                                     // isolate the high-word heap marker from the packed heap metadata
        emitter.instruction(&format!("cmp ecx, 0x{:x}", crate::layout::X86_64_HEAP_MAGIC_HI32)); // verify that this pointer belongs to the elephc x86_64 heap runtime
        emitter.instruction("jne __rt_heap_kind_zero");                         // foreign or freed pointers report heap kind 0
        emitter.instruction("and edx, 0xff");                                   // isolate the low-byte uniform heap kind tag from the packed kind word
        emitter.instruction("mov eax, edx");                                    // return the low-byte heap kind tag in the integer result register
        emitter.instruction("ret");                                             // return the heap kind to the caller

        emitter.label("__rt_heap_kind_zero");
        emitter.instruction("xor eax, eax");                                    // report raw/non-heap kind 0
        emitter.instruction("ret");                                             // return default kind 0
        return;
    }

    emitter.blank();
    emitter.comment("--- runtime: heap_kind ---");
    emitter.label_global("__rt_heap_kind");

    // -- reject null pointers up front --
    emitter.instruction("cbz x0, __rt_heap_kind_zero");                         // null pointers have no heap kind

    // -- heap range check: x0 >= _heap_buf --
    crate::abi::emit_symbol_address(emitter, "x9", "_heap_buf");
    emitter.instruction("cmp x0, x9");                                          // is the pointer below the heap base?
    emitter.instruction("b.lo __rt_heap_kind_zero");                            // non-heap pointers report kind 0

    // -- heap range check: x0 < _heap_buf + _heap_off --
    crate::abi::emit_symbol_address(emitter, "x10", "_heap_off");
    emitter.instruction("ldr x10, [x10]");                                      // load the current bump offset
    emitter.instruction("add x10, x9, x10");                                    // compute the current heap end
    emitter.instruction("cmp x0, x10");                                         // is the pointer at or beyond the heap end?
    emitter.instruction("b.hs __rt_heap_kind_zero");                            // non-heap pointers report kind 0

    // -- load the uniform kind tag from the heap header --
    emitter.instruction("ldr x0, [x0, #-8]");                                   // load the full 64-bit heap kind word from the uniform header
    emitter.instruction("and x0, x0, #0xff");                                   // mask away packed value_type bits and transient GC metadata
    emitter.instruction("ret");                                                 // return the heap kind to the caller

    emitter.label("__rt_heap_kind_zero");
    emitter.instruction("mov x0, #0");                                          // report raw/non-heap kind 0
    emitter.instruction("ret");                                                 // return default kind 0
}

/// Lower bound of a managed-arena range check.
pub enum HeapStart {
    /// Includes the start of the arena, for preserving a legacy range-only probe.
    Arena,
    /// Starts after the first physical header, before code that reads one.
    Payload,
}

/// Branches if the result register falls outside the current managed range.
///
/// This is a range probe only. It does not validate a live allocation or read its header.
pub fn emit_branch_outside_heap(
    emitter: &mut (impl crate::AssemblyEmitter + crate::TargetAbi), start: HeapStart, outside: &str,
) {
    match emitter.arch() {
        Arch::AArch64 => {
            emit_branch_register_outside_heap(
                emitter, "x0", "x9", "x10", start, outside,
            );
        }
        Arch::X86_64 => {
            emit_branch_register_outside_heap(
                emitter, "rax", "r10", "r11", start, outside,
            );
        }
    }
}

/// Branches when an arbitrary candidate register falls outside the current managed range.
///
/// `heap_base` and `scratch` are clobbered. The helper only authenticates the arena range;
/// callers must validate the allocation header before interpreting the payload.
pub fn emit_branch_register_outside_heap(
    emitter: &mut (impl crate::AssemblyEmitter + crate::TargetAbi),
    candidate: &str,
    heap_base: &str,
    scratch: &str,
    start: HeapStart,
    outside: &str,
) {
    crate::abi::emit_symbol_address(emitter, heap_base, "_heap_buf");
    match emitter.arch() {
        Arch::AArch64 => {
            let lower = if matches!(start, HeapStart::Payload) {
                emitter.instruction(&format!("add {scratch}, {heap_base}, #16")); // skip the first physical header
                scratch
            } else {
                heap_base
            };
            emitter.instruction(&format!("cmp {candidate}, {lower}"));          // compare the candidate with the selected lower bound
            emitter.instruction(&format!("b.lo {outside}"));                   // leave the non-managed path without reading a header
            crate::abi::emit_symbol_address(emitter, scratch, "_heap_off");
            emitter.instruction(&format!("ldr {scratch}, [{scratch}]"));        // read the current bump extent
            emitter.instruction(&format!("add {scratch}, {heap_base}, {scratch}")); // derive the exclusive heap end
            emitter.instruction(&format!("cmp {candidate}, {scratch}"));        // compare the candidate with initialized heap storage
            emitter.instruction(&format!("b.hs {outside}"));                   // reject the exclusive end and all higher addresses
        }
        Arch::X86_64 => {
            let lower = if matches!(start, HeapStart::Payload) {
                emitter.instruction(&format!("lea {scratch}, [{heap_base} + 16]")); // skip the first physical header
                scratch
            } else {
                heap_base
            };
            emitter.instruction(&format!("cmp {candidate}, {lower}"));          // compare the candidate with the selected lower bound
            emitter.instruction(&format!("jb {outside}"));                     // leave the non-managed path without reading a header
            crate::abi::emit_load_symbol_to_reg(emitter, scratch, "_heap_off", 0);
            emitter.instruction(&format!("add {scratch}, {heap_base}"));        // derive the exclusive heap end
            emitter.instruction(&format!("cmp {candidate}, {scratch}"));        // compare the candidate with initialized heap storage
            emitter.instruction(&format!("jae {outside}"));                    // reject the exclusive end and all higher addresses
        }
    }
}

#[cfg(test)]
mod tests {
    use super::aarch64_byte_destination;

    /// Byte loads narrow full-width ARM registers while preserving an existing word alias.
    #[test]
    fn byte_load_destination_uses_the_arm_word_register() {
        assert_eq!(aarch64_byte_destination("x10"), "w10");
        assert_eq!(aarch64_byte_destination("w11"), "w11");
    }
}
