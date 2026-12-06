//! Purpose:
//! Owns the native return storage and retirement of Serializable callback results.
//!
//! Called from:
//! - Compiler metadata emission and legacy serialization and hydration adapters.
//!
//! Key details:
//! - Native strings, Mixed cells, and other heap payloads use distinct release conventions.
//! - The compiler selects the checked return representation and validates PHP-visible values.

use crate::{Arch, Emitter, FrameOffset};

/// Dense table encoding for one legacy method's native return storage.
#[derive(Clone, Copy)]
#[repr(u8)]
pub enum SerializableReturnAbi {
    /// A native string pair using the runtime's ordinary string ownership convention.
    String = 0,
    /// A boxed Mixed owner carrying its own PHP tag.
    Mixed = 1,
    /// A void result observed by PHP as null.
    Null = 2,
    /// A scalar value with no heap owner.
    Scalar = 3,
    /// An owned native container, object, or callable pointer.
    Heap = 4,
    /// An inline nullable integer pair with its PHP tag in the second word.
    TaggedScalar = 5,
}

/// Retires a discarded hydration result using its live table encoding and staged result words.
pub fn emit_retire_hydration_result(
    emitter: &mut impl Emitter, pointer: FrameOffset, value: FrameOffset,
) {
    let result = emitter.int_result_reg();
    let arm = emitter.arch() == Arch::AArch64;
    for kind in [
        SerializableReturnAbi::Null, SerializableReturnAbi::Scalar, SerializableReturnAbi::TaggedScalar,
    ] {
        let kind = kind as u8;
        emitter.instruction(&if arm { format!("cmp x0, #{kind}") } else { format!("cmp rax, {kind}") }); // scalar representations carry no owner
        emitter.instruction(if arm { "b.eq __rt_unser_custom_return_retired" } else { "je __rt_unser_custom_return_retired" }); // skip retirement for inert returns
    }
    emitter.emit_branch_if_int_result_zero("__rt_unser_custom_return_string");
    emitter.load_at_offset(result, value.bytes());
    emitter.emit_call_label("__rt_decref_any");
    emitter.emit_jump("__rt_unser_custom_return_retired");
    emitter.label("__rt_unser_custom_return_string");
    emitter.load_at_offset(result, pointer.bytes());
    emitter.emit_call_label("__rt_heap_free_safe");
    emitter.label("__rt_unser_custom_return_retired");
}

/// Retires the boxed owner or native string whose bytes the serializer has consumed.
pub fn emit_retire_serialized_value(
    emitter: &mut impl Emitter, boxed: FrameOffset, string_pointer: FrameOffset,
) {
    let result = emitter.int_result_reg();
    emitter.load_at_offset(result, boxed.bytes());
    emitter.emit_branch_if_int_result_zero("__rt_serializable_raw_cleanup");
    emitter.emit_call_label("__rt_decref_mixed");
    emitter.emit_jump("__rt_serializable_done");
    emitter.label("__rt_serializable_raw_cleanup");
    emitter.load_at_offset(result, string_pointer.bytes());
    emitter.emit_call_label("__rt_heap_free_safe");
    emitter.label("__rt_serializable_done");
}
