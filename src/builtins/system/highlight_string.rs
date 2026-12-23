//! Purpose:
//! Home of the PHP `highlight_string` builtin: its declaration and semantic metadata.
//!
//! Called from:
//! - Checker, EIR, optimizer, ownership, and callable consumers through
//!   `crate::builtins::registry`.
//!
//! Key details:
//! - `__rt_highlight` scans the source with the tokenizer bridge and writes it coloured as
//!   php-src's `zend_highlight()` does, at `error_reporting` = `E_ERROR`, or returns that text
//!   from an internal output buffer.
//! - `check` picks the mode from `$return`, as `print_r()`'s does: a literal `true` returns the
//!   text (`Str`), a literal `false` or none echoes it and answers `true` (`Bool`), and a flag
//!   known only at run time answers a boxed `string|true` (`Mixed`).
//! - The arguments reach the lowering unconverted (`PreserveValues`): it binds them by PHP's
//!   parameter rules, left to right, so a value known only at run time is refused or converted
//!   as PHP would (`crate::codegen::lower_inst::builtins::highlight`).

use crate::builtins::spec::BuiltinCheckCtx;
use crate::errors::CompileError;
use crate::types::PhpType;

builtin! {
    contract: "highlight_string",
    check: check,
    semantics: crate::builtins::semantics::BuiltinSemantics {
        argument_lowering: crate::builtins::semantics::BuiltinArgumentLowering::PreserveValues,
        ..crate::builtins::semantics::runtime_fn_semantics(crate::ir::RuntimeFnId::HighlightString)
    },
}

/// Refuses a statically known array at `string $string` or `bool $return` and types the call by
/// its `$return` flag.
fn check(cx: &mut BuiltinCheckCtx) -> Result<PhpType, CompileError> {
    super::highlight_support::check_highlight(cx, PhpType::Str)
}
