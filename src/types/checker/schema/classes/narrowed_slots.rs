//! Purpose:
//! Retires an inherited class-vtable slot when an override appends optional parameters,
//! makes a required parameter optional in a different frame, or returns its value in a
//! different physical representation than the inherited slot.
//! The override takes a new, wider slot under its own method key; the old slot keeps its
//! number under a generated key so callers compiled against the ancestor still reach it.
//!
//! Called from:
//! - `crate::types::checker::schema::classes::methods::apply_instance_method()` and
//!   `apply_static_method()`.
//!
//! Key details:
//! - The retired slot stays at the ancestor's index, so `assert_inherited_vtable_slots_aligned`
//!   finds it through `ClassInfo::narrowed_vtable_slots` rather than the method key.
//! - Codegen fills the retired slot with an EIR adapter that calls the override with only the
//!   ancestor's parameters, letting ordinary call lowering supply the appended defaults, and
//!   returns through the ancestor's return type, so ordinary return lowering boxes or converts
//!   a narrower result (`current(): int` behind `ArrayIterator::current(): mixed`).
//! - A static slot is retired only for its return: `static::m()` in an ancestor reads the
//!   ancestor's return representation, and static overrides keep their parameter count.

use crate::types::{FunctionSig, NarrowedVtableSlot};

use super::super::validation::{
    appends_optional_parameters, makes_inherited_parameters_optional, optional_parameters_share_abi,
};
use super::state::ClassBuildState;

impl ClassBuildState {
    /// Moves `method_key` to a fresh slot when `child_sig` appends optional parameters to the
    /// inherited `parent_sig`, or makes one of its parameters optional without sharing its
    /// frame, keeping the inherited slot reachable under a generated key.
    ///
    /// `may_adapt` is false for methods whose parameters no adapter may bridge.
    ///
    /// A method without an inherited slot (private, or an instantiated generic) is left alone;
    /// the caller's ordinary slot allocation then assigns the method key its new slot.
    /// `is_static` selects the static vtable instead of the instance one.
    pub(super) fn retire_narrower_vtable_slot(
        &mut self,
        method_key: &str,
        parent_sig: &FunctionSig,
        child_sig: &FunctionSig,
        may_adapt: bool,
        is_static: bool,
    ) {
        let appends = may_adapt && appends_optional_parameters(child_sig, parent_sig);
        let adapts_optional = may_adapt
            && makes_inherited_parameters_optional(child_sig, parent_sig)
            && !optional_parameters_share_abi(child_sig, parent_sig);
        if !appends && !adapts_optional && !return_representation_differs(parent_sig, child_sig) {
            return;
        }
        let (slots, methods) = if is_static {
            (&mut self.static_vtable_slots, &mut self.static_vtable_methods)
        } else {
            (&mut self.vtable_slots, &mut self.vtable_methods)
        };
        let Some(slot) = slots.remove(method_key) else {
            return;
        };
        let inherited_param_count = parent_sig
            .params
            .iter()
            .filter(|(name, _)| {
                name != crate::func_args::HIDDEN_ARGS_PARAM
                    && name != crate::func_args::HIDDEN_ARGC_PARAM
            })
            .count();
        let key = if appends {
            crate::names::narrowed_vtable_slot_key(method_key, inherited_param_count)
        } else {
            crate::names::narrowed_return_vtable_slot_key(method_key, slot)
        };
        methods[slot] = key.clone();
        slots.insert(key.clone(), slot);
        self.narrowed_vtable_slots.insert(
            key,
            NarrowedVtableSlot {
                method: method_key.to_string(),
                is_static,
                signature: parent_sig.clone(),
            },
        );
    }
}

/// Returns true when a caller compiled against `parent_sig` would misread `child_sig`'s result.
///
/// Objects share one pointer representation whatever their class, so covariant object returns
/// keep the slot. By-reference returns keep their own cell protocol and are left alone.
///
/// An undeclared parent return is only inferred, and body inference may still widen it to
/// `mixed` when the override family disagrees (`Checker::widen_untyped_override_family`), so
/// its final shape is unknown here. A declared override of it always takes the adapter, which
/// converts through whatever the parent's final return type turns out to be; an undeclared
/// override is unified with the parent instead.
fn return_representation_differs(parent_sig: &FunctionSig, child_sig: &FunctionSig) -> bool {
    use crate::types::PhpType;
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
