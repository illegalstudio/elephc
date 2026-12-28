//! Purpose:
//! Resolves the caller signature of a vtable slot retired by a widening override, and whether
//! the implementation can fill that slot without an adapter.
//!
//! Called from:
//! - `crate::ir_lower::function::lower_narrowed_vtable_adapters()` and the class-vtable
//!   emission in `crate::codegen_support::runtime::data::user`.
//!
//! Key details:
//! - The checker snapshots the ancestor's signature when it retires the slot, but later passes
//!   still refine untyped parameter storage. The adapter must receive exactly what the ancestor's
//!   call sites pass, so the ancestor that still names the slot by the method key wins.
//! - The snapshot is the fallback when reachability pruned every such ancestor.
//! - The checker retires a slot whenever the representations may still diverge. Only the final
//!   signatures seen here decide whether an adapter is built, so both callers must agree.
//! - Instance and static vtables follow the same rules over separate slot maps.

use std::collections::HashMap;

use super::{ClassInfo, NarrowedVtableSlot};
use crate::types::{FunctionSig, PhpType};

impl ClassInfo {
    /// Returns the retired slots of the static or the instance vtable.
    pub fn narrowed_slots(&self, is_static: bool) -> &HashMap<String, NarrowedVtableSlot> {
        if is_static {
            &self.narrowed_static_vtable_slots
        } else {
            &self.narrowed_vtable_slots
        }
    }

    /// Returns the signature callers compile against for the retired slot `slot_key`.
    ///
    /// Walks the parent chain for the nearest ancestor whose method key still owns the slot's
    /// number and returns that ancestor's final method signature. Returns `None` when
    /// `slot_key` is not a retired slot of this class.
    pub fn narrowed_slot_signature<'a>(
        &'a self,
        slot_key: &str,
        is_static: bool,
        classes: &'a HashMap<String, ClassInfo>,
    ) -> Option<&'a FunctionSig> {
        let slots = |info: &'a ClassInfo| {
            if is_static { &info.static_vtable_slots } else { &info.vtable_slots }
        };
        let narrowed = self.narrowed_slots(is_static).get(slot_key)?;
        let slot = slots(self).get(slot_key).copied();
        let mut seen = std::collections::HashSet::new();
        let mut current = self.parent.as_deref();
        while let Some(name) = current {
            let name = name.trim_start_matches('\\');
            if !seen.insert(name) {
                break;
            }
            let Some(ancestor) = classes.get(name) else { break; };
            if slot.is_some() && slots(ancestor).get(&narrowed.method).copied() == slot {
                let methods = if is_static { &ancestor.static_methods } else { &ancestor.methods };
                if let Some(signature) = methods.get(&narrowed.method) {
                    return Some(signature);
                }
            }
            current = ancestor.parent.as_deref();
        }
        Some(&narrowed.signature)
    }

    /// Returns the method behind the retired slot `slot_key` when its implementation has exactly
    /// the ABI the slot's callers use, so the slot can name that implementation directly.
    ///
    /// Returns `None` when an adapter is needed, when the method is abstract, and when
    /// `slot_key` is not a retired slot of this class.
    pub fn direct_narrowed_slot_method<'a>(
        &'a self,
        slot_key: &str,
        is_static: bool,
        classes: &'a HashMap<String, ClassInfo>,
    ) -> Option<&'a str> {
        let slot = self.narrowed_slots(is_static).get(slot_key)?;
        let owner = if is_static {
            self.static_method_impl_classes.get(&slot.method)?
        } else {
            self.method_impl_classes.get(&slot.method)?
        };
        let owner = classes.get(owner)?;
        let methods = if is_static { &owner.static_methods } else { &owner.methods };
        let physical = methods.get(&slot.method)?;
        let caller = self.narrowed_slot_signature(slot_key, is_static, classes)?;
        same_method_abi(caller, physical).then_some(slot.method.as_str())
    }
}

/// Returns true when a caller compiled against `caller` can enter `physical` unchanged.
///
/// A reference-returning implementation behind a by-value caller counts as the same ABI:
/// `codegen::lower_inst::reference_return_dispatch` recognizes its entry address at the call.
fn same_method_abi(caller: &FunctionSig, physical: &FunctionSig) -> bool {
    let generated = |name: &str| {
        name == crate::func_args::HIDDEN_ARGS_PARAM || name == crate::func_args::HIDDEN_ARGC_PARAM
    };
    let same_params = caller.params.len() == physical.params.len()
        && caller.ref_params == physical.ref_params
        && caller.variadic.is_some() == physical.variadic.is_some()
        && caller.params.iter().zip(&physical.params).all(
            |((caller_name, caller_ty), (physical_name, physical_ty))| {
                generated(caller_name) == generated(physical_name)
                    && (!generated(caller_name) || caller_name == physical_name)
                    && caller_ty.reference_payload_compatible(physical_ty)
            },
        );
    let caller_return = caller.return_type.codegen_repr();
    let physical_return = physical.return_type.codegen_repr();
    same_params
        && (physical.by_ref_return
            || caller_return == physical_return
            || matches!(
                (&caller_return, &physical_return),
                (PhpType::Object(_), PhpType::Object(_))
                    | (PhpType::Void, _)
                    | (_, PhpType::Never)
            ))
}
