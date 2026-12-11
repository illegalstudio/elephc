//! Purpose:
//! Home of the PHP `get_html_translation_table` builtin: its declaration, checker hook and
//! semantic metadata.
//!
//! Called from:
//! - Checker, EIR, optimizer, ownership, and callable consumers through
//!   `crate::builtins::registry`.
//!
//! Key details:
//! - `__rt_get_html_translation_table` is php-src's function of the same name, over entity
//!   tables and charset maps generated from PHP 8.5.10.
//! - The result is typed `array<string, string>` rather than the registry's plain `array`,
//!   so that it can be passed to `strtr()`, which needs string values it can see statically.

use crate::builtins::semantics::{BuiltinResultType, BuiltinSemantics};
use crate::builtins::spec::BuiltinCheckCtx;
use crate::errors::CompileError;
use crate::types::PhpType;

builtin! {
    contract: "get_html_translation_table",
    check: check,
    semantics: semantics(),
}

/// The runtime call, typed by the checker hook at every call site.
const fn semantics() -> BuiltinSemantics {
    let mut semantics = crate::builtins::semantics::runtime_fn_semantics(
        crate::ir::RuntimeFnId::GetHtmlTranslationTable,
    );
    semantics.result_type = BuiltinResultType::Checked;
    semantics
}

/// Returns the hash of strings the runtime helper builds.
fn check(_cx: &mut BuiltinCheckCtx) -> Result<PhpType, CompileError> {
    Ok(PhpType::AssocArray { key: Box::new(PhpType::Str), value: Box::new(PhpType::Str) })
}
