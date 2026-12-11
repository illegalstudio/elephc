//! Purpose:
//! Home of the internal `__elephc_ptr_write_f32` builtin: the compiler-prelude alias of `ptr_write_f32`.
//!
//! Called from:
//! - Injected prelude code (notably `pack_prelude`) through the builtin registry.
//!
//! Key details:
//! - `internal: true` keeps this alias available to preludes under `--php-only`.
//! - Delegates the checker and lowering target to `ptr_write_f32` so the names cannot drift.

builtin! {
    contract: "__elephc_ptr_write_f32",
    check: crate::builtins::pointers::ptr_write_f32::check,
    semantics: crate::builtins::semantics::runtime_fn_semantics(
        crate::ir::RuntimeFnId::PtrWriteF32,
    ),
}
