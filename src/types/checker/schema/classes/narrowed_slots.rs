//! Purpose:
//! Retires an inherited vtable slot, instance or static, when an override appends optional
//! parameters, takes an inherited parameter in a different physical representation, or returns
//! its value in a different one than the inherited slot.
//! The override takes a new, wider slot under its own method key; the old slot keeps its
//! number under a generated key so callers compiled against the ancestor still reach it.
//!
//! Called from:
//! - `crate::types::checker::schema::classes::methods`, for instance and static overrides.
//!
//! Key details:
//! - The retired slot stays at the ancestor's index, so `assert_inherited_vtable_slots_aligned`
//!   finds it through `ClassInfo::narrowed_vtable_slots` rather than the method key.
//! - Codegen fills the retired slot with an EIR adapter that calls the override with only the
//!   ancestor's parameters, letting ordinary call lowering supply the appended defaults, and
//!   returns through the ancestor's return type, so ordinary return lowering boxes or converts
//!   a narrower result (`current(): int` behind `ArrayIterator::current(): mixed`).

use crate::types::{FunctionSig, NarrowedVtableSlot};

use super::super::validation::appends_optional_parameters;
use super::state::ClassBuildState;

impl ClassBuildState {
    /// Moves `method_key` to a fresh slot when a caller compiled against `parent_sig` cannot
    /// enter `child_sig` directly, keeping the inherited slot reachable under a generated key.
    /// `is_static` selects the static vtable; a method keeps one kind along an inheritance chain.
    ///
    /// A method without an inherited slot (private, or an instantiated generic) is left alone;
    /// the caller's ordinary slot allocation then assigns the method key its new slot.
    pub(super) fn retire_narrower_vtable_slot(
        &mut self,
        method_key: &str,
        parent_sig: &FunctionSig,
        child_sig: &FunctionSig,
        may_append: bool,
        is_static: bool,
    ) {
        let appends = may_append && appends_optional_parameters(child_sig, parent_sig);
        if !appends
            && !return_representation_differs(parent_sig, child_sig)
            && !param_representation_differs(method_key, parent_sig, child_sig)
        {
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
/// `mixed` when the override family disagrees (`Checker::unify_untyped_override_returns`), so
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

/// Returns true when a caller compiled against `parent_sig` passes an inherited by-value
/// parameter in another representation than `child_sig` reads (`int $r` overridden by
/// `int|string $r` or by an undeclared `$r`).
///
/// An undeclared parameter travels boxed whatever type body inference gives it. Undeclared
/// variadics are left alone: their collector is an array either way. Magic methods called by the
/// runtime have a fixed parameter ABI, so they never differ here.
fn param_representation_differs(
    method_key: &str,
    parent_sig: &FunctionSig,
    child_sig: &FunctionSig,
) -> bool {
    use crate::types::PhpType;
    if method_key.starts_with("__") && method_key != "__invoke" {
        return false;
    }
    let passed = |sig: &FunctionSig, index: usize| {
        if sig.declared_params.get(index).copied().unwrap_or(false) {
            sig.params[index].1.codegen_repr()
        } else {
            PhpType::Mixed
        }
    };
    let is_variadic = |sig: &FunctionSig, index: usize| {
        sig.variadic.is_some() && sig.variadic.as_deref() == Some(sig.params[index].0.as_str())
    };
    let is_hidden = |sig: &FunctionSig, index: usize| {
        let name = sig.params[index].0.as_str();
        name == crate::func_args::HIDDEN_ARGS_PARAM || name == crate::func_args::HIDDEN_ARGC_PARAM
    };
    (0..parent_sig.params.len().min(child_sig.params.len())).any(|index| {
        if is_hidden(parent_sig, index)
            || is_hidden(child_sig, index)
            || parent_sig.ref_params.get(index).copied().unwrap_or(false)
            || child_sig.ref_params.get(index).copied().unwrap_or(false)
            || is_variadic(parent_sig, index)
            || is_variadic(child_sig, index)
        {
            return false;
        }
        let parent = passed(parent_sig, index);
        let child = passed(child_sig, index);
        parent != child
            && !matches!((&parent, &child), (PhpType::Object(_), PhpType::Object(_)))
    })
}
