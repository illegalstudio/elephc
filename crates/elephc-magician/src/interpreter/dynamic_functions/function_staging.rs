//! Purpose:
//! Prepares descriptor-invoker cells and reference slots for native function calls.
//!
//! Called from:
//! - Native function binding after default materialization and parameter coercion.
//!
//! Key details:
//! - Each staged reference owns its current payload independently of the caller.
//! - Partial staging releases markers, payload leases, and transferred value arguments.
//! - PHP array declarations use boxed slots because native callees can change the array layout.
//! - Compiled nullable integers use an explicit two-word payload/tag slot, never a boxed payload address.
//! - The caller's container keys ride along untouched: staging replaces a by-reference argument's
//!   VALUE with a marker cell but never changes how many entries there are or their order, so the
//!   `named_keys` vector stays index-aligned with `values`.

use super::*;
use crate::runtime_hooks::owner_frames::{with_mutable_runtime_owners, with_runtime_owners};
use elephc_memoir::{
    owner_layout::InvokerSlotWords,
    runtime_invoker_slots::{InvokerMixedSlot, InvokerSlot, InvokerValidationPin},
};

/// Identifies native parameters whose retaining consumers need a persistent boxed reference.
pub(super) fn native_reference_uses_boxed_staging(
    param_type: Option<&EvalParameterType>, tagged_scalar: bool,
) -> bool {
    !tagged_scalar && native_function_raw_ref_kind(param_type).is_none()
}

/// Transfers value arguments or prepares reference markers, rolling back partial staging on errors.
pub(in crate::interpreter) fn stage_native_function_invoker_args(
    function: &NativeFunction,
    variadic_index: Option<usize>,
    bound_args: &mut [BoundMethodArg],
    named_keys: Vec<Option<String>>,
    by_ref_mode: EvalByRefBindingMode<'_>,
    context: &mut ElephcEvalContext,
    values: &mut impl RuntimeValueOps,
) -> Result<BoundNativeFunctionArgs, EvalStatus> {
    debug_assert_eq!(
        named_keys.len(),
        bound_args.len(),
        "every bound native argument owns exactly one container key"
    );
    let mut staged = BoundNativeFunctionArgs {
        evaluation_owners: Vec::new(),
        values: Vec::with_capacity(bound_args.len()),
        ref_slots: Vec::new(),
        named_keys,
    };
    let prepared = with_mutable_runtime_owners(&mut staged, |staged| (|| {
        for (position, bound) in bound_args.iter_mut().enumerate() {
            let param_index = variadic_index.map_or(position, |index| position.min(index));
            let original = bound.value;
            if !function.param_by_ref(param_index) {
                staged.values.push(original);
                bound.value = original.borrowed();
                continue;
            }
            let target = match (&bound.ref_target, by_ref_mode) {
                (Some(target), _) => Some(target.clone()),
                (None, EvalByRefBindingMode::WarnByValue { .. }) => None,
                (None, EvalByRefBindingMode::RequireTarget) => return Err(EvalStatus::RuntimeFatal),
            };
            let (marker, slot) = stage_native_function_shared_ref_arg(
                function.param_type(param_index), function.param_tagged_scalar_ref(param_index), original,
                function.param_boxed_ref(param_index), target, staged, context, values,
            )?;
            staged.values.push(marker);
            if let Some(slot) = slot { staged.ref_slots.push(slot); }
            bound.value = original.borrowed();
            release_expr_result(original, context, values)?;
        }
        Ok(())
    })());
    if let Err(status) = prepared {
        with_mutable_runtime_owners(&mut staged, |staged| {
            let owners = elephc_memoir::runtime_owners::RuntimeOwnerBatch::new(
                std::mem::take(&mut staged.values),
            );
            with_runtime_owners(&owners, || {
                let _ = cleanup_native_function_ref_args(staged, values);
                let _ = owners.release(
                    elephc_memoir::runtime_owners::ReleaseOrder::Forward,
                    elephc_memoir::runtime_owners::CleanupErrorPolicy::Ignore,
                    |value| release_expr_result(value, context, values),
                );
            });
        });
        return Err(status);
    }
    Ok(staged)
}

/// Reuses one staging owner when several boxed parameters name the same persistent reference.
pub(in crate::interpreter) fn stage_native_function_shared_ref_arg(
    param_type: Option<&EvalParameterType>,
    tagged_scalar: bool,
    original: RuntimeCellHandle,
    boxed_storage: bool,
    target: Option<EvalReferenceTarget>,
    staged: &mut BoundNativeFunctionArgs,
    context: &ElephcEvalContext,
    values: &mut impl RuntimeValueOps,
) -> Result<(RuntimeCellHandle, Option<BoundNativeFunctionRefSlot>), EvalStatus> {
    let guarded_writeback = target.as_ref()
        .is_none_or(|target| !generic_reference_contracts(target, context).is_empty());
    if boxed_storage && target.is_some() && native_reference_uses_boxed_staging(param_type, tagged_scalar)
        && values.is_reference(original)?
    {
        let existing = staged.ref_slots.iter().find_map(|existing| match existing {
            BoundNativeFunctionRefSlot::ManagedMixed { original: first, cell, .. }
                if !guarded_writeback && first.as_ptr() == original.as_ptr() =>
                    Some(*cell as *mut *mut crate::value::RuntimeCell),
            BoundNativeFunctionRefSlot::Mixed { original: first, slot, target: Some(_) }
                if first.as_ptr() == original.as_ptr() => Some(slot.as_ptr()),
            _ => None,
        });
        if let Some(existing) = existing {
            return values.invoker_ref_cell(existing).map(|marker| (marker, None));
        }
        if !guarded_writeback {
            let pin = InvokerValidationPin::default();
            let record = pin.as_ptr();
            if let Some(cell) = values.native_mixed_reference_cell(original, record)? {
                let marker = match values.invoker_ref_cell(cell as *mut *mut crate::value::RuntimeCell) {
                    Ok(marker) => marker,
                    Err(status) => {
                        let _ = values.release_native_mixed_reference_cell(cell, record);
                        return Err(status);
                    }
                };
                return Ok((marker, Some(BoundNativeFunctionRefSlot::ManagedMixed { original, cell, pin })));
            }
        }
    }
    stage_native_function_ref_arg(param_type, tagged_scalar, original, target,
        guarded_writeback || !boxed_storage, values)
        .map(|(marker, slot)| (marker, Some(slot)))
}

/// Creates one reference marker and retires an acquired payload if marker allocation fails.
pub(in crate::interpreter) fn stage_native_function_ref_arg(
    param_type: Option<&EvalParameterType>,
    tagged_scalar: bool,
    original: RuntimeCellHandle,
    target: Option<EvalReferenceTarget>,
    guarded_writeback: bool,
    values: &mut impl RuntimeValueOps,
) -> Result<(RuntimeCellHandle, BoundNativeFunctionRefSlot), EvalStatus> {
    if tagged_scalar {
        let tag = values.type_tag(original)?;
        if !matches!(tag, EVAL_TAG_INT | EVAL_TAG_NULL) { return Err(EvalStatus::RuntimeFatal); }
        let original = InvokerSlotWords::new(values.raw_value_word(original)?, tag);
        let slot = InvokerSlot::pin(original);
        let marker = values.invoker_raw_ref_cell(
            slot.as_ref().as_ptr().cast(), EVAL_INVOKER_TAGGED_SCALAR_SOURCE,
        )?;
        return Ok((marker, BoundNativeFunctionRefSlot::TaggedScalar { original, slot, target }));
    }
    match native_function_raw_ref_kind(param_type) {
        Some(NativeFunctionRawRefKind::Scalar { tag }) => {
            let original = values.raw_value_word(original)?;
            // Generated marker writers publish the complete two-word source slot even for
            // scalar tags. Keep the second word addressable so a typed by-ref variadic cannot
            // write past this Rust allocation after its marker enters an Array(Mixed) collector.
            let slot = InvokerSlot::pin(InvokerSlotWords::new(original, 0));
            let marker = values.invoker_raw_ref_cell(
                slot.as_ref().as_ptr().cast(), tag.abi_u64(),
            )?;
            Ok((marker, BoundNativeFunctionRefSlot::RawWord {
                tag,
                original,
                slot,
                target,
                force_writeback: false,
            }))
        }
        Some(NativeFunctionRawRefKind::String) => {
            let ptr = values.raw_value_word(original)?;
            let len = values.raw_value_high_word(original)?;
            let retained = values.retain_raw_string_words(ptr, len)?;
            let slot = InvokerSlot::pin(InvokerSlotWords::new(retained.0, retained.1));
            let marker = values.invoker_raw_ref_cell(
                slot.as_ref().as_ptr().cast(), EVAL_TAG_STRING,
            );
            let marker = match marker {
                Ok(marker) => marker,
                Err(status) => {
                    let _ = values.release_raw_string_words(retained.0, retained.1);
                    return Err(status);
                }
            };
            Ok((marker, BoundNativeFunctionRefSlot::RawString {
                original: InvokerSlotWords::new(retained.0, retained.1),
                slot,
                target,
                force_writeback: false,
            }))
        }
        Some(NativeFunctionRawRefKind::OwnedHeap) => {
            let tag = values.type_tag(original)?;
            let original = values.raw_value_word(original)?;
            let retained = values.retain_raw_heap_word(original)?;
            let slot = InvokerSlot::pin(InvokerSlotWords::new(retained, 0));
            let marker = values.invoker_raw_ref_cell(slot.as_ref().as_ptr().cast(), tag);
            let marker = match marker {
                Ok(marker) => marker,
                Err(status) => {
                    let _ = values.release_raw_heap_word(retained);
                    return Err(status);
                }
            };
            Ok((marker, BoundNativeFunctionRefSlot::OwnedRawWord { original, slot, target }))
        }
        None => {
            // Generic contracts and raw object adapters need a concrete detached value.
            // Only physically boxed parameters can preserve a live PHPRef in this slot.
            let retained = if guarded_writeback && values.is_reference(original)? {
                values.copy_value(original)?
            } else { values.retain(original)? };
            let slot = InvokerMixedSlot::new(retained);
            let marker = match with_runtime_owners(&slot, || values.invoker_ref_cell(slot.as_ptr())) {
                Ok(marker) => marker,
                Err(status) => {
                    let _ = values.release(retained);
                    return Err(status);
                }
            };
            Ok((marker, BoundNativeFunctionRefSlot::Mixed { original, slot, target }))
        }
    }
}

/// Describes native function by-reference parameters that can use typed raw slots.
enum NativeFunctionRawRefKind {
    Scalar { tag: elephc_memoir::ValueTag },
    String,
    OwnedHeap,
}

/// Returns the raw-slot strategy for one supported by-reference parameter.
fn native_function_raw_ref_kind(param_type: Option<&EvalParameterType>) -> Option<NativeFunctionRawRefKind> {
    let param_type = param_type?;
    if param_type.allows_null() || param_type.is_intersection() || param_type.variants().len() != 1 {
        return None;
    }
    match param_type.variants().first()? {
        // Normal function EIR normalizes object references to Mixed. A closure descriptor
        // may retain a raw Object payload; its physical flag selects detached adaptation.
        EvalParameterTypeVariant::Class(_)
        | EvalParameterTypeVariant::Object => None,
        EvalParameterTypeVariant::Iterable => Some(NativeFunctionRawRefKind::OwnedHeap),
        EvalParameterTypeVariant::Array => None,
        EvalParameterTypeVariant::Bool => Some(NativeFunctionRawRefKind::Scalar {
            tag: elephc_memoir::ValueTag::BOOL,
        }),
        EvalParameterTypeVariant::Float => Some(NativeFunctionRawRefKind::Scalar {
            tag: elephc_memoir::ValueTag::FLOAT,
        }),
        EvalParameterTypeVariant::Int => Some(NativeFunctionRawRefKind::Scalar {
            tag: elephc_memoir::ValueTag::INT,
        }),
        EvalParameterTypeVariant::String => Some(NativeFunctionRawRefKind::String),
        _ => None,
    }
}

#[cfg(test)]
mod layout_tests {
    use super::*;

    /// Logical object contracts do not decide whether an invoker has boxed physical storage.
    #[test]
    fn persistent_native_reference_modes_follow_physical_object_layouts() {
        for variant in [EvalParameterTypeVariant::Object, EvalParameterTypeVariant::Class("ReferenceLayoutContract".into())] {
            let exact = EvalParameterType::new(vec![variant.clone()], false);
            let nullable = EvalParameterType::new(vec![variant], true);
            assert!(native_reference_uses_boxed_staging(Some(&exact), false));
            assert!(native_reference_uses_boxed_staging(Some(&nullable), false));
        }
        let mixed = EvalParameterType::new(vec![EvalParameterTypeVariant::Mixed], false);
        assert!(native_reference_uses_boxed_staging(Some(&mixed), false));
        let text = EvalParameterType::new(vec![EvalParameterTypeVariant::String], false);
        assert!(!native_reference_uses_boxed_staging(Some(&text), false));
        let nullable_int = EvalParameterType::new(vec![EvalParameterTypeVariant::Int], true);
        assert!(!native_reference_uses_boxed_staging(Some(&nullable_int), true));
    }
}
