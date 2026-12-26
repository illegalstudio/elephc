//! Purpose:
//! Home of the PHP `cli_set_process_title` builtin: its declaration and semantic metadata.
//!
//! Called from:
//! - Checker, EIR, optimizer, ownership, and callable consumers through
//!   `crate::builtins::registry`.
//!
//! Key details:
//! - `$title` binds as a `string` by PHP's rules at run time, through the caller's
//!   `strict_types`, so the arguments lower with `PreserveValues`: a raw value reaches the
//!   backend's string guard unconverted. A NUL byte is part of the title, as in php-src.
//! - `__rt_cli_set_process_title` overwrites the area of the process's argument and
//!   environment strings, as php-src's CLI does, and warns `Too long` for a title that does not
//!   fit it.

use crate::builtins::semantics::{runtime_fn_semantics, BuiltinArgumentLowering, BuiltinSemantics};

builtin! {
    contract: "cli_set_process_title",
    semantics: BuiltinSemantics {
        argument_lowering: BuiltinArgumentLowering::PreserveValues,
        ..runtime_fn_semantics(crate::ir::RuntimeFnId::CliSetProcessTitle)
    },
}
