//! Purpose:
//! Projects caller storage from descriptor-invoker reference markers.
//!
//! Called from:
//! - The compiler's packed and associative variadic argument writeback.
//!
//! Key details:
//! - The marker borrows a caller slot and carries its native representation.
//! - Callers decide when to retire an old payload and when to free a moved box.

use core::fmt;

use crate::{Emitter, TargetAbi, ValueTag, layout, owner_layout::InvokerSlotWords};

/// Internal Mixed tag identifying an invoker's reference marker.
pub const INVOKER_ARG_REF_CELL_TAG: ValueTag = ValueTag::REFERENCE_CELL;

/// The physical shape of the caller slot borrowed by an invoker reference marker.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
#[repr(transparent)]
pub struct InvokerSourceShape(u8);

impl InvokerSourceShape {
    /// Representation of a caller slot storing an inline nullable integer.
    pub const TAGGED_SCALAR: Self = Self(12);

    /// Uses the ordinary physical representation associated with a runtime value tag.
    pub const fn from_value_tag(tag: ValueTag) -> Self { Self(tag.raw()) }

    /// Returns the private source-shape identity passed through the marker payload.
    pub const fn raw(self) -> u8 { self.0 }
}

impl fmt::Display for InvokerSourceShape {
    /// Keeps emitted decimal source-shape operands identical to the native ABI.
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result { fmt::Display::fmt(&self.0, f) }
}

/// Representation of a caller slot storing an inline nullable integer.
pub const INVOKER_ARG_TAGGED_SCALAR_SOURCE: InvokerSourceShape = InvokerSourceShape::TAGGED_SCALAR;

/// Branches before publication so inline nullable-integer references only receive int or null.
pub fn emit_tagged_scalar_ref_assignment_guard(
    emitter: &mut impl Emitter, tag: &str, valid: &str, invalid: &str,
) {
    match emitter.arch() {
        crate::Arch::AArch64 => {
            crate::emit_compare_value_tag(emitter, tag, crate::ValueTag::INT); // integer payloads fit the existing nullable-integer slot
            emitter.instruction(&format!("b.eq {valid}"));                      // publish the replacement only after validating its actual PHP tag
            crate::emit_compare_value_tag(emitter, tag, crate::ValueTag::NULL); // null uses the same two-word scalar storage
            emitter.instruction(&format!("b.eq {valid}"));                      // preserve the distinction between null and integer zero
        }
        crate::Arch::X86_64 => {
            crate::emit_compare_value_tag(emitter, tag, crate::ValueTag::INT); // integer payloads fit the existing nullable-integer slot
            emitter.instruction(&format!("je {valid}"));                        // publish the replacement only after validating its actual PHP tag
            crate::emit_compare_value_tag(emitter, tag, crate::ValueTag::NULL); // null uses the same two-word scalar storage
            emitter.instruction(&format!("je {valid}"));                        // preserve the distinction between null and integer zero
        }
    }
    emitter.emit_jump(invalid);
}

/// Reads a tagged scalar's actual PHP tag, branching to boxing with an already-zero high word.
pub fn emit_tagged_scalar_ref_source(
    emitter: &mut impl Emitter, source_tag: &str, storage: &str, box_label: &str, ordinary_label: &str,
) {
    match emitter.arch() {
        crate::Arch::AArch64 => {
            emitter.instruction(&format!("cmp {source_tag}, #{INVOKER_ARG_TAGGED_SCALAR_SOURCE}")); // identify inline nullable-integer reference storage
            emitter.instruction(&format!("b.ne {ordinary_label}"));             // other source layouts keep their existing decoding
        }
        crate::Arch::X86_64 => {
            emitter.instruction(&format!("cmp {source_tag}, {INVOKER_ARG_TAGGED_SCALAR_SOURCE}")); // identify inline nullable-integer reference storage
            emitter.instruction(&format!("jne {ordinary_label}"));              // other source layouts keep their existing decoding
        }
    }
    crate::reference_cells::emit_load_high(emitter, source_tag, storage);
    emitter.emit_jump(box_label);
    emitter.label(ordinary_label);
}

/// Loads one invoker marker source shape into a native integer register.
pub fn emit_load_source_shape(
    emitter: &mut impl TargetAbi,
    destination: &str,
    shape: InvokerSourceShape,
) {
    emitter.emit_load_int_immediate(destination, i64::from(shape.raw()));
}

/// Borrows the marker's source representation and the caller slot address.
pub fn emit_project(
    emitter: &mut impl TargetAbi, marker: &str, source_shape: &str, address: &str,
) {
    layout::emit_load_mixed_high(emitter, source_shape, marker);
    layout::emit_load_mixed_low(emitter, address, marker);
}

/// Second word of the destination's inline storage.
pub enum HighWord {
    /// Transfer the replacement's second payload word as-is.
    Payload,
    /// Preserve the PHP tag in an inline nullable-scalar slot.
    Tag,
}

/// Moves an already validated box's payload words into the caller's slot.
pub fn emit_publish_box_payload(
    emitter: &mut impl TargetAbi, destination: &str, replacement: &str, scratch: &str, high: HighWord,
) {
    layout::emit_load_mixed_low(emitter, scratch, replacement);
    emitter.emit_store_to_address(scratch, destination, InvokerSlotWords::WORD);
    match high {
        HighWord::Payload => layout::emit_load_mixed_high(emitter, scratch, replacement),
        HighWord::Tag => layout::emit_load_mixed_tag(emitter, scratch, replacement),
    }
    emitter.emit_store_to_address(scratch, destination, InvokerSlotWords::HIGH);
}

/// Publishes a boxed replacement and returns the displaced owner in a scratch register.
pub fn emit_swap_box(
    emitter: &mut impl TargetAbi, destination: &str, replacement: &str, displaced: &str,
) {
    emitter.emit_load_from_address(displaced, destination, 0);
    emitter.emit_store_to_address(replacement, destination, 0);
}

/// Frees the fresh wrapper after its payload ownership was already transferred.
pub fn emit_retire_moved_box(emitter: &mut impl Emitter, replacement: &str) {
    emitter.emit_reg_move(emitter.int_result_reg(), replacement);
    emitter.emit_call_label("__rt_heap_free");
}

#[cfg(test)]
mod tests {
    use super::{INVOKER_ARG_REF_CELL_TAG, InvokerSourceShape};
    use crate::ValueTag;

    /// Invoker source shapes preserve their versioned reference-marker ABI.
    #[test]
    fn invoker_source_shapes_keep_their_abi_identities() {
        assert_eq!(INVOKER_ARG_REF_CELL_TAG, ValueTag::REFERENCE_CELL);
        assert_eq!(InvokerSourceShape::from_value_tag(ValueTag::MIXED).raw(), 7);
        assert_eq!(InvokerSourceShape::TAGGED_SCALAR.raw(), 12);
    }
}
