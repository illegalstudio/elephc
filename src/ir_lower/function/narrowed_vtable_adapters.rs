//! Purpose:
//! Builds the EIR adapters behind instance- and static-vtable slots retired by widening overrides.
//! A caller compiled against an ancestor passes the ancestor's arguments; the adapter forwards
//! exactly those to the override, so ordinary call lowering converts them to the override's
//! parameter representations and supplies its appended defaults.
//!
//! Called from:
//! - `crate::ir_lower::program` after the interface adapters.
//!
//! Key details:
//! - One adapter per (implementing class, retired slot), shared by every class inheriting it.
//! - The caller signature is the ancestor's final one (`ClassInfo::narrowed_slot_signature`).
//! - No adapter is built when the implementation's final ABI equals the caller's
//!   (`ClassInfo::direct_narrowed_slot_method`); the slot then names the implementation.
//! - The forwarded instance call dispatches through the owner's own slot; a static adapter names
//!   the owner and forwards the called class, so `static` keeps its meaning in the override.
//! - Forwarding only the passed arguments keeps `func_num_args()` equal to the caller's count.
//! - A retired signature carrying generated `func_args` slots also gets a source-ABI adapter,
//!   published in the source-visible vtable, whose caller passes no generated slots. A source
//!   variadic is the exception: its physical adapter fills both vtables.

use std::collections::BTreeMap;

use super::interface_adapters::lower_interface_adapter;
use super::*;
use crate::codegen_support::source_method_adapters::{
    source_visible_signature, uses_physical_func_args_abi, MethodKind,
};

/// Adds one EIR adapter for every implemented retired slot that needs one, in every class.
pub(crate) fn lower_narrowed_vtable_adapters(module: &mut Module) {
    let mut adapters = BTreeMap::new();
    for class in module.class_infos.values() {
        for kind in [MethodKind::Instance, MethodKind::Static] {
            let is_static = kind == MethodKind::Static;
            let implementations = match kind {
                MethodKind::Instance => &class.method_impl_classes,
                MethodKind::Static => &class.static_method_impl_classes,
            };
            for (key, slot) in class.narrowed_slots(is_static) {
                let Some(owner) = implementations.get(&slot.method) else { continue; };
                if class.direct_narrowed_slot_method(key, is_static, &module.class_infos).is_some() {
                    continue;
                }
                let Some(caller) =
                    class.narrowed_slot_signature(key, is_static, &module.class_infos)
                else { continue; };
                let name = |source_abi| {
                    crate::names::narrowed_vtable_adapter_name(owner, key, is_static, source_abi)
                };
                let adapter = |caller| (owner.clone(), slot.method.clone(), caller, kind);
                adapters.insert(name(false), adapter(caller.clone()));
                if !uses_physical_func_args_abi(caller) {
                    continue;
                }
                // A source variadic (a representation change can retire one) has no source
                // projection: `narrowed_vtable_entry` publishes its physical adapter instead.
                let Ok(source) = source_visible_signature(caller) else { continue; };
                adapters.insert(name(true), adapter(source));
            }
        }
    }
    for (name, (owner, method, caller, kind)) in adapters {
        let function = lower_interface_adapter(module, &name, &owner, &method, &caller, kind);
        module.add_function(function);
    }
}
