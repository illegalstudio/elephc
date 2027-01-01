//! Purpose:
//! Home of the PHP `show_source` builtin, the alias of `highlight_file`: its declaration and semantic metadata.
//!
//! Called from:
//! - Checker, EIR, optimizer, ownership, and callable consumers through
//!   `crate::builtins::registry`.
//!
//! Key details:
//! - It behaves as `highlight_file()`, whose runtime names `show_source()` in its diagnostics.
//! - `__rt_highlight` opens the file as php's include does (`include_path`, the executing
//!   script's directory, the local stream wrappers), skips a leading `#!` line, and writes or
//!   returns the source coloured as php-src's `zend_highlight()` does.
//! - `check` picks the mode from `$return`: a literal `false` or none echoes and answers
//!   `true` or `false` (`Bool`); a literal `true` answers the text or `false`, and a flag known
//!   only at run time the text, `true` or `false`, both boxed (`Mixed`).
//! - An include refuses every URL wrapper, so the call links only what a `compress.*://`,
//!   `php://filter` or `phar://` name reads through (`parse_ini_file_requirements`), beside the
//!   tokenizer bridge.
//! - The arguments reach the lowering unconverted (`PreserveValues`): it binds them by PHP's
//!   parameter rules, left to right, so a value known only at run time is refused or converted
//!   as PHP would (`crate::codegen::lower_inst::builtins::highlight`).

use crate::builtins::spec::BuiltinCheckCtx;
use crate::errors::CompileError;
use crate::types::PhpType;

builtin! {
    contract: "show_source",
    check: check,
    semantics: crate::builtins::semantics::BuiltinSemantics {
        argument_lowering: crate::builtins::semantics::BuiltinArgumentLowering::PreserveValues,
        ..crate::builtins::semantics::runtime_fn_semantics(crate::ir::RuntimeFnId::ShowSource)
    },
    requirements: super::highlight_support::highlight_file_requirements,
}

/// Refuses a statically known array at `string $filename` or `bool $return` and types the call
/// by its `$return` flag.
fn check(cx: &mut BuiltinCheckCtx) -> Result<PhpType, CompileError> {
    super::highlight_support::check_highlight(cx, PhpType::Mixed)
}
