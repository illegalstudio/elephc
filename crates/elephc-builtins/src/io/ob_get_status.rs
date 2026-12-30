//! Purpose:
//! Home of the PHP `ob_get_status` builtin: its declaration and semantic metadata.
//!
//! Called from:
//! - Checker, EIR, optimizer, ownership, and callable consumers through `crate::registry`.
//!
//! Key details:
//! - `check` returns `AssocArray<Mixed, Mixed>`: simple mode yields the top
//!   buffer's status (string keys), full mode a list of per-level status arrays.
//! - Every entry reports the default output handler (user handlers unsupported).

use crate::semantics::{
    runtime_fn_semantics, BuiltinResultType, BuiltinSemanticInput, BuiltinSemantics,
};
use crate::spec::BuiltinCheckCtx;
use elephc_core::errors::CompileError;
use elephc_core::value_model::PhpType;

builtin! {
    contract: "ob_get_status",
    check: check,
    semantics: ob_get_status_semantics(),
}

/// Builds semantics whose EIR result matches the backend's boxed status container.
const fn ob_get_status_semantics() -> BuiltinSemantics {
    let mut semantics = runtime_fn_semantics(elephc_ir::RuntimeFnId::ObGetStatus);
    semantics.result_type = BuiltinResultType::Shared(eir_result_type);
    semantics
}

/// Returns Mixed because simple and full modes both box their runtime-selected container.
fn eir_result_type(_input: &BuiltinSemanticInput<'_>) -> PhpType {
    PhpType::Mixed
}

/// Returns `AssocArray<Mixed, Mixed>`: string-keyed status fields in simple mode,
/// an int-keyed list of per-level status arrays in full mode.
fn check(_cx: &mut BuiltinCheckCtx) -> Result<PhpType, CompileError> {
    Ok(PhpType::AssocArray {
        key: Box::new(PhpType::Mixed),
        value: Box::new(PhpType::Mixed),
    })
}
