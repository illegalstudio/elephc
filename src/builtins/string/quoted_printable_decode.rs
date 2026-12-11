//! Purpose:
//! Home of the PHP `quoted_printable_decode` builtin: its declaration and semantic metadata.
//!
//! Called from:
//! - Checker, EIR, optimizer, ownership, and callable consumers through
//!   `crate::builtins::registry`.
//!
//! Key details:
//! - `__rt_quoted_printable_decode` decodes `=XX` and drops soft line breaks like php-src.

use crate::ir::{RuntimeCallTarget, UnaryStringRuntime};

builtin! {
    contract: "quoted_printable_decode",
    semantics: crate::builtins::semantics::unary_string_runtime(
        RuntimeCallTarget::UnaryString(UnaryStringRuntime::QuotedPrintableDecode),
        crate::ir::Effects::PURE,
    ),
}
