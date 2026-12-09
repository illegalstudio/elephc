//! Purpose:
//! Home of the PHP `stripcslashes` builtin: its declaration and semantic metadata.
//!
//! Called from:
//! - Checker, EIR, optimizer, ownership, and callable consumers through
//!   `crate::builtins::registry`.
//!
//! Key details:
//! - `__rt_stripcslashes` decodes the C escapes, `\\x` hex and octal escapes like php-src.

use crate::ir::{RuntimeCallTarget, UnaryStringRuntime};

builtin! {
    contract: "stripcslashes",
    semantics: crate::builtins::semantics::unary_string_runtime(
        RuntimeCallTarget::UnaryString(UnaryStringRuntime::StripCSlashes),
        crate::ir::Effects::PURE,
    ),
}
