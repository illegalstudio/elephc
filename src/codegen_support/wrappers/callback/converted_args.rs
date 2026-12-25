//! Purpose:
//! Converts boxed callback arguments to the callee's declared types inside their spill slots,
//! and owns the strings those conversions allocate until the callee has returned.
//!
//! Called from:
//! - `crate::codegen_support::wrappers::callback::emit_callback_wrapper()`.
//!
//! Key details:
//! - `__rt_mixed_cast_string` allocates for boxed strings and objects, and returns scratch or
//!   static bytes otherwise. `__rt_heap_free_safe` ignores the latter, so no tag check is needed.
//! - Each converted slot is linked in the exception cleanup chain right after its conversion: a
//!   later conversion can run `__toString()`, and a user comparator can throw.
//! - Callees borrow their string parameters, so the wrapper is always the one to free them.

use crate::codegen_support::abi;
use crate::codegen_support::emit::Emitter;
use crate::types::PhpType;

use super::{align16, visible_arg_slot_offset, DeferredCallbackWrapper};

/// Frame bytes that keep the callee's integer and float results across the releases.
const RESULT_BYTES: usize = 16;

/// Frame layout of the cleanup records for the strings one wrapper converts.
pub(super) struct ConvertedStringOwners {
    /// Visible argument indexes whose spill slot owns a converted string, in argument order.
    args: Vec<usize>,
    /// Stack-pointer-relative offset of the first record; the saved result follows the last one.
    base: usize,
}

impl ConvertedStringOwners {
    /// Selects the arguments whose converted string the wrapper frees, placing records at `base`.
    ///
    /// Nothing is selected when the callee may return one of its arguments.
    pub(super) fn plan(wrapper: &DeferredCallbackWrapper, base: usize) -> Self {
        let releases = wrapper
            .direct_return_type
            .as_ref()
            .is_some_and(|ty| !return_may_alias_string_arg(ty));
        let args = match (&wrapper.target_visible_arg_types, releases) {
            (Some(targets), true) => wrapper
                .visible_arg_types
                .iter()
                .zip(targets)
                .enumerate()
                .filter(|(_, (incoming, target))| {
                    needs_conversion(incoming, target) && target.codegen_repr() == PhpType::Str
                })
                .map(|(idx, _)| idx)
                .collect(),
            _ => Vec::new(),
        };
        Self { args, base }
    }

    /// Returns the frame bytes the records and the saved result need, or zero without owners.
    pub(super) fn frame_bytes(&self) -> usize {
        if self.args.is_empty() {
            0
        } else {
            align16(self.result_offset() - self.base + RESULT_BYTES)
        }
    }

    /// Returns the stack offset of the record that guards the `position`-th owned string.
    fn record_offset(&self, position: usize) -> usize {
        self.base + position * abi::CALL_OPERAND_OWNER_RECORD_BYTES
    }

    /// Returns the stack offset of the saved callee result.
    fn result_offset(&self) -> usize {
        self.record_offset(self.args.len())
    }

    /// Links argument `idx`'s spill slot in the cleanup chain when the wrapper owns its string.
    fn publish(&self, emitter: &mut Emitter, idx: usize, slot_offset: usize) {
        let Some(position) = self.args.iter().position(|arg| *arg == idx) else {
            return;
        };
        let owner = abi::tertiary_scratch_reg(emitter);
        abi::emit_frame_slot_address(emitter, owner, slot_offset);
        abi::emit_link_call_operand_owner_at_stack(
            emitter,
            owner,
            false,
            self.record_offset(position),
        );
    }

    /// Unlinks and frees every converted string, preserving the callee's result registers.
    ///
    /// The stack pointer must be back at the wrapper's frame base. All records are unlinked
    /// before the first release, newest first.
    pub(super) fn release(&self, emitter: &mut Emitter, frame_size: usize) {
        if self.args.is_empty() {
            return;
        }
        let int_result = abi::int_result_reg(emitter);
        let float_result = abi::float_result_reg(emitter);
        let result_offset = self.result_offset();
        emitter.comment("release strings converted from boxed callback arguments");
        abi::emit_store_to_sp(emitter, int_result, result_offset);
        abi::emit_store_to_sp(emitter, float_result, result_offset + 8);
        for position in (0..self.args.len()).rev() {
            abi::emit_unlink_call_operand_owner_at_stack(emitter, self.record_offset(position));
        }
        for idx in &self.args {
            let slot_offset = visible_arg_slot_offset(emitter, frame_size, *idx);
            abi::load_at_offset(emitter, int_result, slot_offset);
            abi::emit_call_label(emitter, "__rt_heap_free_safe");
        }
        abi::emit_load_temporary_stack_slot(emitter, int_result, result_offset);
        abi::emit_load_temporary_stack_slot(emitter, float_result, result_offset + 8);
    }
}

/// Returns whether the runtime passes a box where the callee declares another representation.
fn needs_conversion(incoming: &PhpType, target: &PhpType) -> bool {
    incoming.codegen_repr() == PhpType::Mixed && target.codegen_repr() != PhpType::Mixed
}

/// Returns whether a result of this type could point into a converted string argument.
///
/// A raw string can be the argument itself or a slice of it. A tagged scalar spans registers
/// that `ConvertedStringOwners::release` does not save, so it is treated the same way. Boxes and
/// containers hold their own copy of a string.
fn return_may_alias_string_arg(ty: &PhpType) -> bool {
    matches!(ty.codegen_repr(), PhpType::Str | PhpType::TaggedScalar)
}

/// Converts every boxed visible argument to its target type, in argument order.
///
/// The converted value replaces the box pointer in the argument's spill slot, where the
/// argument pushes read it. The boxes stay borrowed from the runtime helper.
pub(super) fn convert_boxed_args(
    emitter: &mut Emitter,
    incoming_types: &[PhpType],
    target_types: &[PhpType],
    frame_size: usize,
    owners: &ConvertedStringOwners,
) {
    for (idx, (incoming, target)) in incoming_types.iter().zip(target_types).enumerate() {
        if !needs_conversion(incoming, target) {
            continue;
        }
        let slot_offset = visible_arg_slot_offset(emitter, frame_size, idx);
        let result = abi::int_result_reg(emitter);
        let target = target.codegen_repr();
        if matches!(target, PhpType::Void | PhpType::Never) {
            continue;
        }
        abi::load_at_offset(emitter, result, slot_offset);
        match target {
            PhpType::Bool => {
                abi::emit_call_label(emitter, "__rt_mixed_cast_bool");
                abi::store_at_offset(emitter, result, slot_offset);
            }
            PhpType::Int | PhpType::Resource(_) => {
                abi::emit_call_label(emitter, "__rt_mixed_cast_int");
                abi::store_at_offset(emitter, result, slot_offset);
            }
            PhpType::Float => {
                abi::emit_call_label(emitter, "__rt_mixed_cast_float");
                abi::store_at_offset(emitter, abi::float_result_reg(emitter), slot_offset);
            }
            PhpType::Str => {
                abi::emit_call_label(emitter, "__rt_mixed_cast_string");
                let (ptr, len) = abi::string_result_regs(emitter);
                abi::store_at_offset(emitter, ptr, slot_offset);
                abi::store_at_offset(emitter, len, slot_offset - 8);
                owners.publish(emitter, idx, slot_offset);
            }
            _ => {
                abi::emit_call_label(emitter, "__rt_mixed_unbox");
                let payload = unboxed_payload_reg(emitter);
                abi::store_at_offset(emitter, payload, slot_offset);
            }
        }
    }
}

/// Returns the register in which `__rt_mixed_unbox` leaves the low payload word.
fn unboxed_payload_reg(emitter: &Emitter) -> &'static str {
    match emitter.target.arch {
        crate::codegen_support::platform::Arch::AArch64 => "x1",
        crate::codegen_support::platform::Arch::X86_64 => "rdi",
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::codegen_support::platform::Target;

    const TARGETS: [&str; 5] =
        ["macos-aarch64", "ios-arm64", "ios-sim-arm64", "linux-aarch64", "linux-x86_64"];

    /// Emits a two-argument `mixed` to `target_arg` adapter for a callee returning `return_ty`.
    fn emit_adapter(target: &str, target_arg: PhpType, return_ty: PhpType) -> String {
        let mut emitter = Emitter::new(Target::parse(target).unwrap());
        let wrapper = DeferredCallbackWrapper {
            label: "adapter".to_string(),
            visible_arg_types: vec![PhpType::Mixed, PhpType::Mixed],
            target_visible_arg_types: Some(vec![target_arg.clone(), target_arg]),
            capture_types: Vec::new(),
            descriptor_prefix_types: Vec::new(),
            descriptor_return_type: None,
            direct_return_type: Some(return_ty),
            invocation_scope_class_id: -1,
        };
        super::super::emit_callback_wrapper(&mut emitter, &wrapper);
        emitter.output()
    }

    /// Every ABI guards the first string before converting the second one, and frees both only
    /// after the callee returned and both guards were unlinked.
    #[test]
    fn converted_strings_are_guarded_then_freed_on_all_targets() {
        for target in TARGETS {
            let asm = emit_adapter(target, PhpType::Str, PhpType::Int);
            let at = |needle: &str| {
                asm.match_indices(needle).map(|(index, _)| index).collect::<Vec<_>>()
            };
            let casts = at("__rt_mixed_cast_string");
            let links = at("publish temporary call operand owner");
            let unlinks = at("detach temporary call operand owner");
            let frees = at("__rt_heap_free_safe");
            let call = if target == "linux-x86_64" { at("call r12") } else { at("blr x19") };
            assert_eq!(
                (casts.len(), links.len(), call.len(), unlinks.len(), frees.len()),
                (2, 2, 1, 2, 2),
                "{target}: {asm}"
            );
            assert!(casts[0] < links[0] && links[0] < casts[1] && casts[1] < links[1], "{target}");
            assert!(links[1] < call[0] && call[0] < unlinks[0], "{target}");
            assert!(unlinks[1] < frees[0], "{target}: a release must not see a stale guard");
        }
    }

    /// A callee that may return its argument keeps the converted strings alive, and a scalar
    /// parameter owns nothing.
    #[test]
    fn aliasing_results_and_scalar_parameters_release_nothing_on_all_targets() {
        for target in TARGETS {
            for (arg, ret) in [(PhpType::Str, PhpType::Str), (PhpType::Int, PhpType::Int)] {
                let asm = emit_adapter(target, arg, ret);
                assert!(!asm.contains("__rt_heap_free_safe"), "{target}: {asm}");
                assert!(!asm.contains("_exc_call_frame_top"), "{target}: {asm}");
            }
        }
    }
}
