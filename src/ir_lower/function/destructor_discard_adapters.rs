//! Purpose:
//! Builds the EIR adapters the runtime calls for destructors that return an owned value.
//!
//! Called from:
//! - `crate::ir_lower::program` after the narrowed vtable adapters.
//!
//! Key details:
//! - One adapter per implementing class, selected by `ClassInfo::destructor_discard_adapter`.
//! - The adapter calls `__destruct()` as an expression statement, so ordinary call lowering
//!   releases the result the runtime would otherwise leak; explicit calls keep the method's
//!   own return ABI.
//! - The runtime passes only the receiver, so the adapter omits the hidden `func_get_args()`
//!   collector and its call to `__destruct()` supplies an empty one.

use std::collections::BTreeMap;

use super::interface_adapters::lower_interface_adapter;
use super::*;

/// Adds one void EIR adapter for every destructor whose result needs releasing.
pub(crate) fn lower_destructor_discard_adapters(module: &mut Module) {
    let key = crate::names::php_symbol_key("__destruct");
    let mut adapters = BTreeMap::new();
    for class in module.class_infos.values() {
        let Some(name) = class.destructor_discard_adapter(&module.class_infos) else { continue; };
        let Some(owner) = class.method_impl_classes.get(&key) else { continue; };
        let Some(sig) = module.class_infos.get(owner).and_then(|info| info.methods.get(&key)) else { continue; };
        let mut caller = sig.clone();
        caller.return_type = PhpType::Void;
        caller.declared_return = false;
        caller.by_ref_return = false;
        crate::func_args::strip_hidden_args_collector(&mut caller);
        adapters.insert(name, (owner.clone(), caller));
    }
    for (name, (owner, caller)) in adapters {
        let function = lower_interface_adapter(
            module, &name, &owner, &key, &caller,
            crate::codegen_support::source_method_adapters::MethodKind::Instance,
        );
        module.add_function(function);
    }
}
