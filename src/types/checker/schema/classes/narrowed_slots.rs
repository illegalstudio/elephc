//! Purpose:
//! Retires an inherited instance- or static-vtable slot when an override appends optional
//! parameters, or takes a parameter or returns its value in a different physical representation
//! than the inherited slot. The override takes a new slot under its own method key; the old slot
//! keeps its number under a generated key so callers compiled against the ancestor still reach it.
//!
//! Called from:
//! - `crate::types::checker::schema::classes::methods`, for instance and static methods.
//!
//! Key details:
//! - The retired slot stays at the ancestor's index, so `assert_inherited_vtable_slots_aligned`
//!   finds it through `ClassInfo::narrowed_slots()` rather than the method key.
//! - Codegen fills the retired slot with an EIR adapter that calls the override with only the
//!   ancestor's parameters, letting ordinary call lowering convert them and supply the appended
//!   defaults, and returns through the ancestor's return type, so ordinary return lowering boxes
//!   or converts a narrower result (`current(): int` behind `ArrayIterator::current(): mixed`).
//! - Untyped parameters and generic `array` parameters get their final storage after this point.
//!   Their slots are retired whenever that storage may differ; a slot whose final ABI did not
//!   change names the override directly (`ClassInfo::direct_narrowed_slot_method`).

use crate::types::checker::Checker;
use crate::types::{FunctionSig, NarrowedVtableSlot, PhpType};

use super::super::validation::appends_optional_parameters;
use super::state::ClassBuildState;

impl ClassBuildState {
    /// Moves `method_key` to a fresh slot when `child_sig` appends optional parameters to the
    /// inherited `parent_sig` or may exchange values in another representation, keeping the
    /// inherited slot reachable under a generated key.
    ///
    /// `instantiated` marks an instantiated generic class. Its siblings must number their slots
    /// alike although their type arguments travel differently, so it always retires the slot.
    /// A method without an inherited slot (private, or an instantiated generic) is left alone;
    /// the caller's ordinary slot allocation then assigns the method key its new slot.
    pub(super) fn retire_narrower_vtable_slot(
        &mut self,
        method_key: &str,
        parent_sig: &FunctionSig,
        child_sig: &FunctionSig,
        may_append: bool,
        is_static: bool,
        instantiated: bool,
    ) {
        let appends = may_append && appends_optional_parameters(child_sig, parent_sig);
        if !appends
            && !instantiated
            && !return_representation_differs(parent_sig, child_sig)
            && !parameter_representation_may_differ(parent_sig, child_sig)
        {
            return;
        }
        let (methods, slots, narrowed) = if is_static {
            (
                &mut self.static_vtable_methods,
                &mut self.static_vtable_slots,
                &mut self.narrowed_static_vtable_slots,
            )
        } else {
            (&mut self.vtable_methods, &mut self.vtable_slots, &mut self.narrowed_vtable_slots)
        };
        let Some(slot) = slots.remove(method_key) else {
            return;
        };
        let key = if appends {
            crate::names::narrowed_vtable_slot_key(method_key, source_params(parent_sig).count())
        } else {
            crate::names::narrowed_representation_vtable_slot_key(method_key, slot)
        };
        methods[slot] = key.clone();
        slots.insert(key.clone(), slot);
        narrowed.insert(
            key,
            NarrowedVtableSlot {
                method: method_key.to_string(),
                signature: parent_sig.clone(),
            },
        );
    }
}

/// Lists the indexes of the parameters the source declares, without generated `func_args` slots.
fn source_params(sig: &FunctionSig) -> impl Iterator<Item = usize> + '_ {
    sig.params
        .iter()
        .enumerate()
        .filter(|(_, (name, _))| {
            name != crate::func_args::HIDDEN_ARGS_PARAM
                && name != crate::func_args::HIDDEN_ARGC_PARAM
        })
        .map(|(index, _)| index)
}

/// Returns true when a caller compiled against `parent_sig` may pass some inherited parameter in
/// a representation `child_sig` does not read.
///
/// The answer is conservative where storage is still open: call sites sharpen a generic `array`
/// parameter per class, and an untyped by-value parameter is boxed only when EIR signatures are
/// built, except when it was inferred `callable`.
fn parameter_representation_may_differ(parent_sig: &FunctionSig, child_sig: &FunctionSig) -> bool {
    source_params(parent_sig).zip(source_params(child_sig)).any(|(parent, child)| {
        let open = |sig: &FunctionSig, index: usize| {
            let by_ref = sig.ref_params.get(index).copied().unwrap_or(false);
            let declared = sig.declared_params.get(index).copied().unwrap_or(false);
            (!declared && !by_ref) || Checker::is_generic_array_hint(&sig.params[index].1)
        };
        open(parent_sig, parent)
            || open(child_sig, child)
            || !parent_sig.params[parent].1.reference_payload_compatible(&child_sig.params[child].1)
    })
}

/// Returns true when a caller compiled against `parent_sig` would misread `child_sig`'s result.
///
/// Objects share one pointer representation whatever their class, so covariant object returns
/// keep the slot. By-reference returns keep their own cell protocol and are left alone.
///
/// An undeclared parent return is only inferred, and body inference may still widen it to
/// `mixed` when the override family disagrees (`Checker::unify_untyped_override_return`), so
/// its final shape is unknown here. A declared override of it always takes the adapter, which
/// converts through whatever the parent's final return type turns out to be; an undeclared
/// override is unified with the parent instead.
fn return_representation_differs(parent_sig: &FunctionSig, child_sig: &FunctionSig) -> bool {
    if parent_sig.by_ref_return || child_sig.by_ref_return {
        return false;
    }
    if !parent_sig.declared_return {
        return child_sig.declared_return
            && !matches!(child_sig.return_type.codegen_repr(), PhpType::Mixed | PhpType::Never);
    }
    let parent = parent_sig.return_type.codegen_repr();
    let child = child_sig.return_type.codegen_repr();
    if parent == child {
        return false;
    }
    !matches!(
        (&parent, &child),
        (PhpType::Object(_), PhpType::Object(_)) | (PhpType::Void, _) | (_, PhpType::Never)
    )
}
