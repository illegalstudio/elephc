//! Purpose:
//! Shares the by-reference argument bridge helpers used by eval-dispatched AOT
//! methods and constructors.
//!
//! Called from:
//! - `crate::codegen::eval_method_helpers`
//! - `crate::codegen::eval_constructor_helpers`
//! - `crate::codegen::lower_inst::builtins::eval`
//!
//! Key details:
//! - The generated eval bridge writes back through the original eval `Mixed`
//!   cells after native AOT methods mutate by-reference argument storage.
//! - Persistent `Mixed` references stay live in the pointer slot and need no payload copyback.
//! - Legacy boxed values use copyback; supported typed scalar,
//!   string, array, iterable, and object references use raw ABI storage that is
//!   boxed again during writeback.

use elephc_memoir::cleanup::NativeOwnerRelease;
use elephc_memoir::reference_cells::eval_writeback::{self, ArgumentStorage, ArgumentWriteback};

use crate::codegen::emit::Emitter;
use crate::codegen::emit_box_current_value_as_mixed;
use crate::types::{FunctionSig, PhpType};

/// Describes the stack storage for one eval-supplied by-reference argument.
#[derive(Clone)]
pub(crate) struct EvalRefArgSlot {
    pub(crate) param_index: usize,
    pub(crate) param_ty: PhpType,
    pub(crate) raw_offset: usize,
    pub(crate) original_offset: usize,
    /// Whether this staging slot owns its raw heap value independently from the argument array.
    pub(crate) raw_refcounted_owned: bool,
}

/// Gives each mutable Mixed ref slot an owner only after all fallible argument preparation.
/// Native assignment consumes this owner, while unchanged slots release it during writeback.
pub(crate) fn emit_acquire_mixed_ref_args(
    emitter: &mut Emitter,
    ref_slots: &[EvalRefArgSlot],
    argument_temp_bytes: usize,
) {
    for slot in ref_slots.iter().filter(|slot| slot.param_ty.codegen_repr() == PhpType::Mixed) {
        slot.writeback(argument_temp_bytes).emit_acquire_mixed(emitter);
    }
}

/// Returns true when an eval bridge by-reference parameter can be staged safely.
pub(crate) fn eval_ref_param_supported(ty: &PhpType) -> bool {
    matches!(
        ty.codegen_repr(),
        PhpType::Mixed
            | PhpType::Int
            | PhpType::Bool
            | PhpType::Float
            | PhpType::Str
            | PhpType::Array(_)
            | PhpType::AssocArray { .. }
            | PhpType::Iterable
            | PhpType::Object(_)
            | PhpType::TaggedScalar
    )
}

/// Returns true when every by-reference parameter in a native signature is bridgeable.
pub(crate) fn eval_signature_ref_params_supported(signature: &FunctionSig) -> bool {
    signature.params.iter().enumerate().all(|(index, (_, ty))| {
        !signature.ref_params.get(index).copied().unwrap_or(false)
            || eval_ref_param_supported(ty)
    })
}

/// Normalizes a sparse ref-parameter vector to the visible parameter count.
pub(crate) fn eval_normalized_ref_params(param_count: usize, ref_params: &[bool]) -> Vec<bool> {
    (0..param_count)
        .map(|index| ref_params.get(index).copied().unwrap_or(false))
        .collect()
}

/// Converts visible parameter types to the ABI shape used by eval bridge calls.
pub(crate) fn eval_abi_param_types_for_refs(
    param_types: &[PhpType],
    ref_params: &[bool],
) -> Vec<PhpType> {
    param_types
        .iter()
        .enumerate()
        .map(|(index, ty)| {
            if ref_params.get(index).copied().unwrap_or(false) {
                PhpType::Int
            } else {
                ty.codegen_repr()
            }
        })
        .collect()
}

/// Plans the stack offsets for eval by-reference argument cells.
pub(crate) fn eval_ref_arg_slots(
    param_types: &[PhpType],
    ref_params: &[bool],
    raw_refcounted_owned: bool,
) -> Vec<EvalRefArgSlot> {
    let total = ref_params.iter().filter(|is_ref| **is_ref).count();
    let mut seen = 0usize;
    let mut slots = Vec::with_capacity(total);
    for (param_index, is_ref) in ref_params.iter().enumerate() {
        if !*is_ref {
            continue;
        }
        let reverse_index = total - seen - 1;
        let (raw_offset, original_offset) = eval_writeback::argument_slot_offsets(reverse_index);
        slots.push(EvalRefArgSlot {
            param_index,
            param_ty: param_types[param_index].codegen_repr(),
            raw_offset,
            original_offset,
            raw_refcounted_owned,
        });
        seen += 1;
    }
    slots
}

/// Returns the temporary outgoing-argument stack slot size for one ABI argument.
pub(crate) fn eval_arg_temp_slot_size(ty: &PhpType) -> usize {
    if matches!(ty.codegen_repr(), PhpType::Void | PhpType::Never) {
        0
    } else {
        16
    }
}

impl EvalRefArgSlot {
    /// Resolves the latest temporary stack base to Memoir's staged writeback words.
    fn writeback(&self, stack_offset: usize) -> ArgumentWriteback {
        ArgumentWriteback::new(
            stack_offset + self.raw_offset,
            stack_offset + self.original_offset,
            self.param_index,
        )
    }
}

/// Writes changed native reference arguments back into their original eval cells.
pub(crate) fn emit_write_back_ref_args(
    emitter: &mut Emitter,
    ref_slots: &[EvalRefArgSlot],
    stack_offset: usize,
    label_prefix: &str,
) {
    for slot in ref_slots {
        let writeback = slot.writeback(stack_offset);
        let storage = match slot.param_ty.codegen_repr() {
            PhpType::Mixed => {
                writeback.emit_mixed(emitter, label_prefix);
                continue;
            }
            PhpType::Int => ArgumentStorage::Int,
            PhpType::Bool => ArgumentStorage::Bool,
            PhpType::Float => ArgumentStorage::Float,
            PhpType::Str => ArgumentStorage::String,
            PhpType::TaggedScalar => ArgumentStorage::TaggedScalar,
            PhpType::Array(_) => ArgumentStorage::Refcounted(NativeOwnerRelease::IndexedArray),
            PhpType::AssocArray { .. } => ArgumentStorage::Refcounted(NativeOwnerRelease::Hash),
            PhpType::Iterable => ArgumentStorage::Refcounted(NativeOwnerRelease::Dynamic),
            PhpType::Object(_) => ArgumentStorage::Refcounted(NativeOwnerRelease::Object),
            _ => continue,
        };
        writeback.emit_typed(
            emitter, label_prefix, storage, slot.raw_refcounted_owned,
            |emitter| emit_box_current_value_as_mixed(emitter, &slot.param_ty),
        );
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::codegen::platform::{Arch, Target};

    /// Every target acquires only boxed mutable ref slots and balances unchanged writeback.
    #[test]
    fn mixed_reference_activation_owners_are_balanced_on_every_target() {
        let slots = eval_ref_arg_slots(&[PhpType::Mixed, PhpType::Int], &[true, true], false);
        for name in ["macos-aarch64", "ios-arm64", "ios-sim-arm64", "linux-aarch64", "linux-x86_64"] {
            let target = Target::parse(name).unwrap();
            let mut emitter = Emitter::new(target);
            emit_acquire_mixed_ref_args(&mut emitter, &slots, 64);
            let acquisition = emitter.output();
            assert_eq!(acquisition.matches("__rt_incref").count(), 1, "{name}");
            assert!(!acquisition.contains("__rt_heap_alloc"), "{name}");
            let expected = if target.arch == Arch::AArch64 {
                "ldr x0, [sp, #96]"
            } else {
                "mov rax, QWORD PTR [rsp + 96]"
            };
            assert!(acquisition.contains(expected), "{name}: {acquisition}");
            let mut emitter = Emitter::new(target);
            emit_write_back_ref_args(&mut emitter, &slots, 0, "refs");
            let writeback = emitter.output();
            let reference_probe = writeback.find("__rt_reference_is").unwrap();
            let legacy_copyback = writeback.find("refs_ref_0_release_string").unwrap();
            assert!(reference_probe < legacy_copyback,
                "{name}: live references must bypass legacy payload replacement");
            let unchanged = writeback.find("refs_ref_0_unchanged").unwrap();
            assert!(writeback[unchanged..].contains("__rt_decref_mixed"), "{name}");
        }
    }

    /// An unchanged refcounted argument is retired only when the staging slot owns its lease.
    #[test]
    fn typed_reference_writeback_retires_only_the_staged_owners_on_every_target() {
        for name in ["macos-aarch64", "ios-arm64", "ios-sim-arm64", "linux-aarch64", "linux-x86_64"] {
            let target = Target::parse(name).unwrap();
            for owned in [false, true] {
                let slots = eval_ref_arg_slots(&[PhpType::Array(Box::new(PhpType::Int))], &[true], owned);
                let mut emitter = Emitter::new(target);
                emit_write_back_ref_args(&mut emitter, &slots, 0, "refs");
                let assembly = emitter.output();
                assert_eq!(assembly.matches("__rt_decref_array").count(), 1 + usize::from(owned), "{name}: {assembly}");
                assert_eq!(assembly.matches("__rt_decref_any").count(), usize::from(owned), "{name}: {assembly}");
            }
        }
    }
}
