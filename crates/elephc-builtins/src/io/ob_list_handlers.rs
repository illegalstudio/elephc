//! Purpose:
//! Home of the PHP `ob_list_handlers` builtin: its declaration and semantic metadata.
//!
//! Called from:
//! - Checker, EIR, optimizer, ownership, and callable consumers through `crate::registry`.
//!
//! Key details:
//! - `check` returns `Array<Str>` (the macro cannot express array returns inline):
//!   one "default output handler" entry per active buffer level.

use crate::spec::BuiltinCheckCtx;
use elephc_core::errors::CompileError;
use elephc_core::value_model::PhpType;

builtin! {
    contract: "ob_list_handlers",
    check: check,
    semantics: crate::semantics::runtime_fn_semantics(
        elephc_ir::RuntimeFnId::ObListHandlers,
    ),
}

/// Returns `Array<Str>`: one "default output handler" name per active buffer level.
fn check(_cx: &mut BuiltinCheckCtx) -> Result<PhpType, CompileError> {
    Ok(PhpType::Array(Box::new(PhpType::Str)))
}
