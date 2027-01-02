//! Purpose:
//! Home of the PHP `arsort` builtin: its single-source registry declaration and semantic target.
//!
//! Called from:
//! - Checker, EIR, optimizer, ownership, and callable consumers through `crate::builtins::registry`.
//!
//! Key details:
//! - The contract takes `$array` by reference and an optional `int $flags`.
//!   The `ref` marker on `array` is mandatory — it is what makes
//!   by-reference mutation lower correctly (ir_lower reads `ref_params` from the registry sig).
//! - The shared key-sort checker accepts concrete arrays, declared `array` places, and boxed
//!   element cells that nested lowering guards at runtime.
//! - `PreservePackedKeys` promotes a packed list to an int-keyed hash before the call so
//!   the value sort keeps each original key.

builtin! {
    contract: "arsort",
    check: super::key_sort::check,
    semantics: crate::builtins::semantics::with_argument_lowering(
        crate::builtins::semantics::runtime_fn_semantics(crate::ir::RuntimeFnId::Arsort),
        crate::builtins::semantics::BuiltinArgumentLowering::PreservePackedKeys,
    ),
}
