//! Purpose:
//! Builds the EIR adapters behind instance- and static-vtable slots retired by widening overrides.
//! A caller compiled against an ancestor passes the ancestor's arguments; the adapter forwards
//! exactly those to the override, so ordinary call lowering supplies its appended defaults.
//!
//! Called from:
//! - `crate::ir_lower::program` after the interface adapters.
//!
//! Key details:
//! - One adapter per (implementing class, retired slot), shared by every class inheriting it.
//! - The caller signature is the ancestor's final one (`ClassInfo::narrowed_slot_signature`).
//! - The forwarded call dispatches through the owner's wider slot, so a later override that
//!   inherits the retired slot without redeclaring the method still runs its own body.
//! - Forwarding only the passed arguments keeps `func_num_args()` equal to the caller's count.
//! - A static adapter calls `static::method()` with the called class it received, which finds the
//!   owner's fresh slot the same way.
//! - A retired signature carrying generated `func_args` slots also gets a source-ABI adapter,
//!   published in the source-visible vtable, whose caller passes no generated slots. A source
//!   variadic is the exception: its physical adapter fills both vtables.

use std::collections::BTreeMap;

use super::interface_adapters::lower_method_adapter;
use super::*;

/// Adds one EIR adapter for every implemented retired slot of every class in the module.
pub(crate) fn lower_narrowed_vtable_adapters(module: &mut Module) {
    let mut adapters = BTreeMap::new();
    for class in module.class_infos.values() {
        for is_static in [false, true] {
            let adapter_name = if is_static {
                crate::names::narrowed_static_vtable_adapter_name
            } else {
                crate::names::narrowed_vtable_adapter_name
            };
            let owners = if is_static { &class.static_method_impl_classes } else { &class.method_impl_classes };
            for (key, slot) in class.narrowed_slots(is_static) {
                let Some(owner) = owners.get(&slot.method) else { continue; };
                let Some(caller) = class.narrowed_slot_signature(key, is_static, &module.class_infos) else { continue; };
                let name = adapter_name(owner, key, false);
                adapters.insert(name, (owner.clone(), slot.method.clone(), caller.clone(), is_static));
                if !crate::codegen_support::source_method_adapters::uses_physical_func_args_abi(caller) {
                    continue;
                }
                // A source variadic (a return-shape override can retire one) has no source
                // projection: `narrowed_vtable_entry` publishes its physical adapter instead.
                let Ok(source) =
                    crate::codegen_support::source_method_adapters::source_visible_signature(caller)
                else { continue; };
                let name = adapter_name(owner, key, true);
                adapters.insert(name, (owner.clone(), slot.method.clone(), source, is_static));
            }
        }
    }
    for (name, (owner, method, caller, is_static)) in adapters {
        let function = lower_method_adapter(module, &name, &owner, &method, &caller, is_static);
        module.add_function(function);
    }
}
