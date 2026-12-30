//! Purpose:
//! Acquires a packed array owner with the element layout required by native reference writeback.
//!
//! Called from:
//! - The compiler adapts a borrowed boxed array payload to a typed frame slot.
//!
//! Key details:
//! - Matching storage is retained and incompatible empty storage is replaced by a typed array.
//! - A conversion never consumes the lease held by the source reference.

use crate::{Arch, ArrayValueType, Emitter, ValueTag};

/// Native continuations selected by the caller for one array writeback.
pub struct WritebackLabels<'a> {
    /// Keep a payload whose layout already matches.
    pub keep: &'a str,
    /// Continue with a retained or converted owner.
    pub done: &'a str,
    /// Continue with a newly converted owner.
    pub converted: &'a str,
}

/// Acquires an independently owned array result with the requested payload representation.
///
/// The host supplies the PHP diagnostic for incompatible layouts.
pub fn emit_owned_indexed_array<E: Emitter, S>(
    state: &mut S,
    host_emitter: fn(&mut S) -> &mut E,
    element_tag: ArrayValueType,
    convertible: bool,
    labels: WritebackLabels<'_>,
    incompatible: impl FnOnce(&mut S),
) {
    let WritebackLabels { keep, done, converted } = labels;
    let boxed_tag = ValueTag::MIXED;
    let emitter = host_emitter(state);
    match emitter.arch() {
        Arch::AArch64 => {
            crate::values::packed_slots::emit_load_length(emitter, "x9", "x0");
            emitter.instruction(&format!("cbz x9, {}_empty", converted));       // an empty array only needs the element layout
            crate::heap_kind::emit_load_metadata(emitter, "x9", "x0");
            crate::values::array_header::emit_extract_value_tag_aarch64(emitter, "x9", "x9");
            crate::emit_compare_array_value_type(emitter, "x9", element_tag);   // do the slots already have the element layout?
            emitter.instruction(&format!("b.eq {}", keep));                     // yes: the typed contract is exact
            if convertible {
                crate::emit_compare_array_value_type(emitter, "x9", boxed_tag); // are the slots boxed Mixed cells?
                emitter.instruction(&format!("b.ne {}_fail", converted));       // any other layout cannot be converted
                crate::emit_load_array_value_type(emitter, "x1", element_tag);  // pass the element tag the typed local expects
                emitter.instruction("bl __rt_array_unbox_slots");               // build an owned raw-slot copy of the array
                emitter.instruction(&format!("cbnz x0, {}", converted));        // a non-null copy means every element matched
            } else {
                emitter.instruction(&format!("b {}_widen", converted));         // raw typed slots widen into boxed Mixed cells
            }
        }
        Arch::X86_64 => {
            crate::values::packed_slots::emit_load_length(emitter, "r10", "rax");
            emitter.instruction("test r10, r10");                               // is the written-back array empty?
            emitter.instruction(&format!("je {}_empty", converted));            // an empty array only needs the element layout
            crate::heap_kind::emit_load_metadata(emitter, "r10", "rax");
            crate::values::array_header::emit_extract_value_tag_x86_64(emitter, "r10", "r10");
            crate::emit_compare_array_value_type(emitter, "r10", element_tag);  // do the slots already have the element layout?
            emitter.instruction(&format!("je {}", keep));                       // yes: the typed contract is exact
            if convertible {
                crate::emit_compare_array_value_type(emitter, "r10", boxed_tag); // are the slots boxed Mixed cells?
                emitter.instruction(&format!("jne {}_fail", converted));        // any other layout cannot be converted
                crate::emit_load_array_value_type(emitter, "rdi", element_tag);
                emitter.instruction("call __rt_array_unbox_slots");             // build an owned raw-slot copy of the array
                emitter.instruction("test rax, rax");                           // a non-null copy means every element matched
                emitter.instruction(&format!("jne {}", converted));             // keep the converted owned copy
            } else {
                emitter.emit_jump(&format!("{}_widen", converted));
            }
        }
    }
    if !convertible {
        // An `array<mixed>` local holds boxed slots: a callee that left raw typed slots (an
        // array of objects, ints, strings) is widened into an owned boxed copy. The helper
        // consumes one owner, so the borrowed cell payload is retained first.
        emitter.label(&format!("{}_widen", converted));
        crate::incref::emit_retain_result(emitter);
        match emitter.arch() {
            Arch::AArch64 => {
                crate::heap_kind::emit_load_metadata(emitter, "x1", "x0");
                crate::values::array_header::emit_extract_value_tag_aarch64(emitter, "x1", "x1");
            }
            Arch::X86_64 => {
                emitter.instruction("mov rdi, rax");                            // pass the retained array to the widening helper
                crate::heap_kind::emit_load_metadata(emitter, "rsi", "rax");
                crate::values::array_header::emit_extract_value_tag_x86_64(emitter, "rsi", "rsi");
            }
        }
        emitter.emit_call_label("__rt_array_to_mixed");
        emitter.emit_jump(converted);
    }
    emitter.label(&format!("{}_fail", converted));
    incompatible(state);
    let emitter = host_emitter(state);
    emitter.label(keep);
    crate::incref::emit_retain_result(emitter);
    emitter.emit_jump(done);
    // An empty array holds no element to check, but its header still says how the slots it
    // grows are laid out: one with another layout (a callee's emptied `array<mixed>`) is
    // replaced by a fresh empty array of the element layout, which `__rt_array_unbox_slots`
    // builds without reading a slot when the source is empty.
    emitter.label(&format!("{}_empty", converted));
    match emitter.arch() {
        Arch::AArch64 => {
            crate::heap_kind::emit_load_metadata(emitter, "x9", "x0");
            crate::values::array_header::emit_extract_value_tag_aarch64(emitter, "x9", "x9");
            crate::emit_compare_array_value_type(emitter, "x9", element_tag);   // is it already laid out for the element type?
            emitter.instruction(&format!("b.eq {}", keep));                     // yes: keep it
            crate::emit_load_array_value_type(emitter, "x1", element_tag);      // pass the element tag the typed local expects
            emitter.instruction("bl __rt_array_unbox_slots");                   // build a fresh owned empty array of that layout
        }
        Arch::X86_64 => {
            crate::heap_kind::emit_load_metadata(emitter, "r10", "rax");
            crate::values::array_header::emit_extract_value_tag_x86_64(emitter, "r10", "r10");
            crate::emit_compare_array_value_type(emitter, "r10", element_tag);  // is it already laid out for the element type?
            emitter.instruction(&format!("je {}", keep));                       // yes: keep it
            crate::emit_load_array_value_type(emitter, "rdi", element_tag);
            emitter.instruction("call __rt_array_unbox_slots");                 // build a fresh owned empty array of that layout
        }
    }
    emitter.emit_jump(converted);
    emitter.label(converted);
    emitter.label(done);
}
