//! Purpose:
//! Tracks exact eval argument leases through native binding and their eventual cleanup.
//!
//! Called from:
//! - Eval argument boundaries and native function or descriptor entry.
//!
//! Key details:
//! - Shared Rust metadata identifies an existing owner without acquiring another PHP alias.
//! - A pending owner is consumed only when its exact native cell acquires a parameter binding.
//! - The originating boundary unlinks consumed records or retires still-pending owners.

use super::*;
pub(super) use elephc_memoir::runtime_argument_owner::RuntimeArgumentOwner as ArgumentValueOwner;
use elephc_memoir::runtime_argument_owner::{
    RuntimeArgumentCleanupOwner as ArgumentCleanupOwner, associate_unpacked_argument_owners,
};
use elephc_memoir::runtime_owners::RuntimeOwnerBatch;
use crate::runtime_hooks::owner_frames::{RuntimeOwners, RuntimeOwnerSlot};
use crate::value::RuntimeCell;

impl RuntimeOwners for BoundMethodArg {
    /// Defaults, conversions and variadic keys own leases independently of source descriptors.
    fn visit_owned_slots(&self, visit: &mut dyn FnMut(*const *mut RuntimeCell)) {
        self.value.visit_owned_slots(visit);
        for (key, _) in &self.variadic_ref_targets { key.visit_owned_slots(visit); }
    }
}

/// Gives borrowed argument descriptors exact provenance while their original boundary owns cleanup.
pub(super) fn own_evaluated_call_arguments(
    arguments: Vec<EvaluatedCallArg>,
    reference_candidate: impl Fn(&EvaluatedCallArg, usize) -> bool,
) -> (Vec<EvaluatedCallArg>, Vec<ArgumentCleanupOwner>) {
    let mut owners = Vec::with_capacity(arguments.len());
    let arguments = arguments.into_iter().enumerate().map(|(index, mut argument)| {
        if !argument.value.is_borrowed() {
            let owner = ArgumentCleanupOwner::new(argument.value, reference_candidate(&argument, index));
            if let Some(reference) = owner.reference() { argument.evaluation_owner = Some(reference); }
            owners.push(owner);
        }
        argument.value = argument.value.borrowed();
        argument
    }).collect();
    (arguments, owners)
}

/// Associates extracted array argument leases with their descriptors in linear time.
pub(super) fn own_unpacked_call_argument_owners(
    arguments: &mut [EvaluatedCallArg], values: RuntimeOwnerBatch,
) -> Vec<ArgumentCleanupOwner> {
    associate_unpacked_argument_owners(
        arguments, values,
        |arg| arg.ref_target.as_ref().map(|_| arg.value),
        |arg, owner| arg.evaluation_owner = owner,
    )
}

/// Prepares only outer source leases matching this invocation's managed native references.
pub(super) fn pin_native_call_evaluation_owners(
    arguments: &BoundNativeFunctionArgs, context: &mut ElephcEvalContext,
    values: &mut impl RuntimeValueOps,
) -> Result<(), EvalStatus> {
    if arguments.evaluation_owners.is_empty() { return Ok(()); }
    let managed = arguments.ref_slots.iter().filter_map(|slot| match slot {
        BoundNativeFunctionRefSlot::ManagedMixed { original, cell, pin } => Some((original.as_ptr() as usize, (*cell, pin.as_ptr()))),
        _ => None,
    }).collect::<std::collections::HashMap<_, _>>();
    for owner in &arguments.evaluation_owners {
        let Some(value) = owner.value() else { continue; };
        if let Some((cell, staging)) = managed.get(&(value.as_ptr() as usize)) {
            let previous = owner.try_pin(*cell, *staging, |value, pin, cell, staging| {
                values.pin_native_reference_argument_owner(value, pin, cell, staging)
            })?;
            if let Some(previous) = previous { release_expr_result(previous, context, values)?; }
        }
    }
    Ok(())
}

/// Retains a borrowed result before consuming every argument owner in its original order.
pub(super) fn finish_eval_argument_owners(
    result: Result<RuntimeCellHandle, EvalStatus>, owners: impl AsRef<[ArgumentCleanupOwner]>,
    context: &mut ElephcEvalContext, values: &mut impl RuntimeValueOps,
) -> Result<RuntimeCellHandle, EvalStatus> {
    let result = result.and_then(|value| promote_borrowed_result(value, values))
        .map(RuntimeOwnerSlot::new);
    finish_eval_argument_slots(result, owners.as_ref(), context, values, release_eval_argument_owner)
}

/// Retires a detached value or the owner returned when unlinking a native reference pin.
pub(super) fn release_eval_argument_owner(
    owner: &ArgumentCleanupOwner, context: &mut ElephcEvalContext, values: &mut impl RuntimeValueOps,
) -> Result<(), EvalStatus> {
    match owner.take(|pin| values.take_native_reference_argument_owner(pin))? {
        Some(value) => release_expr_result(value, context, values),
        None => Ok(()),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Binder values and variadic keys contribute only their own distinct retained fields.
    #[test]
    fn bound_argument_owners_exclude_borrowed_reference_metadata() {
        let value = RuntimeCellHandle::from_raw(8usize as *mut RuntimeCell);
        let key = RuntimeCellHandle::from_raw(16usize as *mut RuntimeCell);
        let arguments = vec![
            BoundMethodArg { value, ref_target: None, variadic_ref_targets: vec![
                (key, EvalReferenceTarget::Cell { cell: value.borrowed() }),
            ] },
            BoundMethodArg { value, ref_target: None, variadic_ref_targets: Vec::new() },
            BoundMethodArg { value: value.borrowed(), ref_target: None, variadic_ref_targets: Vec::new() },
        ];
        let mut slots = Vec::new();
        arguments.visit_owned_slots(&mut |slot| slots.push(slot as usize));
        assert_eq!(slots.len(), 3, "two independent value owners and one variadic key");
        assert_eq!(slots.iter().copied().collect::<std::collections::HashSet<_>>().len(), 3);
        assert!(slots.contains(&(arguments[0].value.owner_slot() as usize)));
        assert!(slots.contains(&(arguments[0].variadic_ref_targets[0].0.owner_slot() as usize)));
        assert!(slots.contains(&(arguments[1].value.owner_slot() as usize)));
        assert!(!slots.contains(&(arguments[2].value.owner_slot() as usize)));
    }

}
