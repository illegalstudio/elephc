//! Purpose:
//! Home of the PHP `utf8_encode` builtin: its declaration and semantic metadata.
//!
//! Called from:
//! - Checker, EIR, optimizer, ownership, and callable consumers through
//!   `crate::builtins::registry`.
//!
//! Key details:
//! - `__rt_utf8_encode` widens every ISO-8859-1 byte above 0x7F to two UTF-8 bytes.
//! - The PHP 8.2 deprecation comes from the contract: the call lowering raises it.

use crate::ir::{RuntimeCallTarget, UnaryStringRuntime};

builtin! {
    contract: "utf8_encode",
    semantics: crate::builtins::semantics::unary_string_runtime(
        RuntimeCallTarget::UnaryString(UnaryStringRuntime::Utf8Encode),
        crate::ir::Effects::PURE,
    ),
}
