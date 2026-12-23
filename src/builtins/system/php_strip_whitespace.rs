//! Purpose:
//! Home of the PHP `php_strip_whitespace` builtin: its declaration and semantic metadata.
//!
//! Called from:
//! - Checker, EIR, optimizer, ownership, and callable consumers through
//!   `crate::builtins::registry`.
//!
//! Key details:
//! - `__rt_highlight` opens the file as php's include does, skips a leading `#!` line, and
//!   returns the source as php-src's `zend_strip()` writes it: no comments, each run of
//!   whitespace one space, a newline after a heredoc's closing label. A file it cannot open
//!   answers an empty string after the stream's warnings.
//! - The name links what `highlight_file()`'s does (`highlight_file_requirements`).
//! - The arguments reach the lowering unconverted (`PreserveValues`): it binds them by PHP's
//!   parameter rules, left to right, so a value known only at run time is refused or converted
//!   as PHP would (`crate::codegen::lower_inst::builtins::highlight`).

use crate::builtins::spec::BuiltinCheckCtx;
use crate::errors::CompileError;
use crate::types::PhpType;

builtin! {
    contract: "php_strip_whitespace",
    check: check,
    semantics: crate::builtins::semantics::BuiltinSemantics {
        argument_lowering: crate::builtins::semantics::BuiltinArgumentLowering::PreserveValues,
        ..crate::builtins::semantics::runtime_fn_semantics(crate::ir::RuntimeFnId::PhpStripWhitespace)
    },
    requirements: super::highlight_support::highlight_file_requirements,
}

/// Refuses a statically known array at `string $filename` and answers the declared `string`.
fn check(cx: &mut BuiltinCheckCtx) -> Result<PhpType, CompileError> {
    crate::types::checker::builtins::reject_hooked_array_args_at_string_params(cx)?;
    Ok(PhpType::Str)
}
