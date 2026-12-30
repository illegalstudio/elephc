//! Purpose:
//! Home of the PHP `proc_nice` builtin: shared-contract binding and AOT semantics.
//!
//! Called from:
//! - `crate::registry` through the inventory submission below.
//!
//! Key details:
//! - The prelude's `__elephc_proc_nice` calls `nice()` through the bridge and raises
//!   php-src's super-user warning on failure.

use crate::spec::BuiltinCheckCtx;
use elephc_core::errors::CompileError;
use elephc_core::value_model::PhpType;

builtin! {
    contract: "proc_nice",
    check: check,
    semantics: super::scalar_semantics(super::bool_result),
}

/// Refuses sandboxed targets and answers `bool`.
fn check(cx: &mut BuiltinCheckCtx) -> Result<PhpType, CompileError> {
    super::check_spawning(cx, PhpType::Bool)
}
