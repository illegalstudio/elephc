//! Purpose:
//! Resolves the caller signature of an instance- or static-vtable slot that an override with
//! another ABI retired.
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

use std::collections::HashMap;

use super::{ClassInfo, NarrowedVtableSlot};
use crate::types::FunctionSig;

impl ClassInfo {
    /// Returns the retired instance slots, or the retired static ones when `is_static`.
    pub fn narrowed_slots(&self, is_static: bool) -> &HashMap<String, NarrowedVtableSlot> {
        if is_static { &self.narrowed_static_vtable_slots } else { &self.narrowed_vtable_slots }
    }

    /// Returns the class whose body answers `method`, among static or instance methods.
    pub fn method_impl_class(&self, method: &str, is_static: bool) -> Option<&String> {
        if is_static {
            self.static_method_impl_classes.get(method)
        } else {
            self.method_impl_classes.get(method)
        }
    }

    /// Returns the signature callers compile against for the retired slot `slot_key`.
    ///
    /// Walks the parent chain for the nearest ancestor whose method key still owns the slot's
    /// number and returns that ancestor's final method signature. Returns `None` when
    /// `slot_key` is not a retired slot of this class's instance or, with `is_static`, static
    /// vtable.
    pub fn narrowed_slot_signature<'a>(
        &'a self,
        slot_key: &str,
        is_static: bool,
        classes: &'a HashMap<String, ClassInfo>,
    ) -> Option<&'a FunctionSig> {
        let slots = |info: &'a ClassInfo| {
            if is_static { &info.static_vtable_slots } else { &info.vtable_slots }
        };
        let methods = |info: &'a ClassInfo| {
            if is_static { &info.static_methods } else { &info.methods }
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
                if let Some(signature) = methods(ancestor).get(&narrowed.method) {
                    return Some(signature);
                }
            }
            current = ancestor.parent.as_deref();
        }
        Some(&narrowed.signature)
    }
}
