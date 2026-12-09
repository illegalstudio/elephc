//! Purpose:
//! Home of the PHP `utf8_decode` builtin: its declaration and semantic metadata.
//!
//! Called from:
//! - Checker, EIR, optimizer, ownership, and callable consumers through
//!   `crate::builtins::registry`.
//!
//! Key details:
//! - `__rt_utf8_decode` follows php-src: an illegal sequence or a character above U+00FF
//!   becomes one `?`.
//! - The PHP 8.2 deprecation comes from the contract: the call lowering raises it.

use crate::ir::{RuntimeCallTarget, UnaryStringRuntime};

builtin! {
    contract: "utf8_decode",
    semantics: crate::builtins::semantics::unary_string_runtime(
        RuntimeCallTarget::UnaryString(UnaryStringRuntime::Utf8Decode),
        crate::ir::Effects::PURE,
    ),
}
