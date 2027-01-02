//! Purpose:
//! Home of the PHP `str_ireplace` builtin: its declaration and semantic metadata.
//!
//! Called from:
//! - Checker, EIR, optimizer, ownership, and callable consumers through
//!   `crate::builtins::registry`.
//!
//! Key details:
//! - Shares the array and `$count` forms, result type and effects of `str_replace`; those calls
//!   are lowered to `crate::str_replace_prelude` helpers.

use crate::builtins::semantics::{runtime_fn_semantics, BuiltinSemantics};

builtin! {
    contract: "str_ireplace",
    semantics: str_ireplace_semantics(),
}

/// Builds the case-insensitive runtime semantics with `str_replace()`'s result and effects.
const fn str_ireplace_semantics() -> BuiltinSemantics {
    let mut semantics = runtime_fn_semantics(crate::ir::RuntimeFnId::StrIreplace);
    semantics.result_type = super::str_replace::RESULT_TYPE;
    semantics.effects = super::str_replace::EFFECTS;
    semantics.validation = super::str_replace::VALIDATION;
    semantics
}
