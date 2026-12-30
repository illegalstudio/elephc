//! Builtin dynamic-callable policy and internal-array-pointer operations, shared by
//! `builtins` (registry declarations) and `codegen_support` (dispatch lowering).
//! Extracted from the root crate so the dispatch code can depend on `elephc-ir`
//! instead of on the root.

use elephc_core::value_model::PhpType;

use crate::RuntimeFnId;

/// Explains whether and how a builtin participates in dynamic callable dispatch.
pub type CallableSourceFn = for<'a> fn(Option<&'a PhpType>) -> bool;

/// Explains whether and how a builtin participates in dynamic callable dispatch.
#[derive(Clone, Copy, Debug)]
pub enum BuiltinCallablePolicy {
    /// Direct, first-class, and runtime-known dynamic callable paths are supported.
    Dynamic(CallableSourceFn),
    /// Only direct calls work; PHP forbids first-class and generic dynamic invocation.
    DirectOnly(&'static str),
    /// Dynamic dispatch eligibility is defined by the typed builtin target descriptor.
    DynamicRuntime(RuntimeFnId),
    /// Direct and first-class calls work, but runtime-selected names are unsupported.
    StaticOnly(&'static str),
}

pub use elephc_core::builtin_semantics::ArrayPointerOp;
