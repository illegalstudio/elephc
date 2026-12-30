//! Purpose:
//! Selects the adapter the runtime calls in place of a destructor whose result needs releasing.
//!
//! Called from:
//! - `crate::ir_lower::function::lower_destructor_discard_adapters()` and the
//!   `_class_destruct_ptrs` emission in `crate::codegen_support::runtime::data::user`.
//!
//! Key details:
//! - An explicit `$o->__destruct()` call keeps the method's result, so the method returns it
//!   like any other method. The runtime ignores what it gets back from a destructor, which
//!   would leak a string or a refcounted result, so its table entry calls the method through
//!   an adapter that discards the result with ordinary ownership cleanup.

use std::collections::HashMap;

use super::ClassInfo;
use crate::value_model::PhpType;

impl ClassInfo {
    /// Returns the EIR adapter name the runtime must call for this class's destructor, or
    /// `None` when the implementing destructor's result needs no release.
    pub fn destructor_discard_adapter(&self, classes: &HashMap<String, ClassInfo>) -> Option<String> {
        let key = elephc_chopper::syntax::names::php_symbol_key("__destruct");
        let owner = self.method_impl_classes.get(&key)?;
        let sig = classes.get(owner)?.methods.get(&key)?;
        let ty = sig.return_type.codegen_repr();
        // A by-reference result can own a return ref-cell whatever its payload type.
        let owns_result = sig.by_ref_return
            || matches!(ty, PhpType::Str | PhpType::Callable)
            || ty.is_refcounted();
        // `func_num_args()`/`func_get_args()` add a hidden collector the runtime never fills;
        // the adapter drops it and lets its own call pass an empty one.
        let mut source_sig = sig.clone();
        crate::func_args::strip_hidden_args_collector(&mut source_sig);
        (owns_result && source_sig.params.is_empty())
            .then(|| elephc_chopper::syntax::names::destructor_discard_adapter_name(owner))
    }
}
