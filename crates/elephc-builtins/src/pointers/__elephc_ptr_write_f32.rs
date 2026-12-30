//! Purpose:
//! Home of the internal `__elephc_ptr_write_f32` builtin: the compiler-prelude alias of `ptr_write_f32`.
//!
//! Called from:
//! - Injected prelude code (notably `pack_prelude`) through the builtin registry.
//!
//! Key details:
//! - `internal: true`: never PHP-visible, so `--strict-php` keeps prelude code compiling.
//! - Delegates the checker and lowering target to `ptr_write_f32` so the names cannot drift.

builtin! {
    contract: "__elephc_ptr_write_f32",
    check: crate::pointers::ptr_write_f32::check,
    semantics: crate::semantics::runtime_fn_semantics(
        elephc_ir::RuntimeFnId::PtrWriteF32,
    ),
}
