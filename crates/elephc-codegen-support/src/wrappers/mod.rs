//! Purpose:
//! Shared native wrapper emitters for callables, callbacks, extern trampolines, and fibers.
//! Keeps wrapper generation available to EIR codegen without depending on legacy function emission.
//!
//! Called from:
//! - `crate::codegen` lowerers and `crate::codegen_support::driver_support`.
//!
//! Key details:
//! - Wrapper ABI shapes must stay synchronized with callable descriptors and runtime fiber layout.

mod callback;
mod fiber;

use elephc_core::builtin_semantics::FunctionSig;
use elephc_core::value_model::PhpType;

pub use callback::{emit_callback_wrapper, emit_extern_callback_trampoline};
pub use fiber::emit_fiber_wrapper;

/// Metadata for a generated native callback wrapper.
pub struct DeferredCallbackWrapper {
    pub label: String,
    pub visible_arg_types: Vec<PhpType>,
    pub target_visible_arg_types: Option<Vec<PhpType>>,
    pub capture_types: Vec<PhpType>,
    pub descriptor_prefix_types: Vec<PhpType>,
    pub descriptor_return_type: Option<PhpType>,
    /// Dense lexical class id of the PHP callsite, or `-1` for global scope.
    ///
    /// Descriptor-backed runtime callbacks execute later, but PHP visibility still answers to
    /// the callsite that entered the runtime helper. Hardcoding it in the wrapper preserves that
    /// site exactly without descriptor-creation capture or process-global mutable state.
    pub invocation_scope_class_id: i64,
}

/// Metadata for a C-ABI callback trampoline backed by a callable descriptor slot.
pub struct DeferredExternCallbackTrampoline {
    pub label: String,
    pub descriptor_slot_label: String,
    pub visible_arg_types: Vec<PhpType>,
    pub return_type: PhpType,
}

/// Metadata for a generated runtime Fiber wrapper around a PHP callable.
pub struct DeferredFiberWrapper {
    pub label: String,
    pub sig: FunctionSig,
    pub visible_param_count: usize,
    pub hidden_arg_types: Vec<PhpType>,
    /// Whether descriptor captures must be retained for a closure frame that owns hidden params.
    pub retain_hidden_args_for_closure_call: bool,
    pub use_descriptor_invoker: bool,
}
