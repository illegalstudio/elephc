//! Purpose:
//! Home of the PHP `soundex` builtin: its declaration and semantic metadata.
//!
//! Called from:
//! - Checker, EIR, optimizer, ownership, and callable consumers through
//!   `crate::builtins::registry`.
//!
//! Key details:
//! - `__rt_soundex` reads only ASCII letters and always returns four bytes, `0000` for a
//!   string without letters.

use crate::ir::{RuntimeCallTarget, UnaryStringRuntime};

builtin! {
    contract: "soundex",
    semantics: crate::builtins::semantics::unary_string_runtime(
        RuntimeCallTarget::UnaryString(UnaryStringRuntime::Soundex),
        crate::ir::Effects::PURE,
    ),
}
