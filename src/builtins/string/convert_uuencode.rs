//! Purpose:
//! Home of the PHP `convert_uuencode` builtin: its declaration and semantic metadata.
//!
//! Called from:
//! - Checker, EIR, optimizer, ownership, and callable consumers through
//!   `crate::builtins::registry`.
//!
//! Key details:
//! - `__rt_convert_uuencode` writes php-src's format: 45-byte lines, a length character per
//!   line, a backtick for a zero value and a closing backtick line.

use crate::ir::{RuntimeCallTarget, UnaryStringRuntime};

builtin! {
    contract: "convert_uuencode",
    semantics: crate::builtins::semantics::unary_string_runtime(
        RuntimeCallTarget::UnaryString(UnaryStringRuntime::ConvertUuencode),
        crate::ir::Effects::PURE,
    ),
}
