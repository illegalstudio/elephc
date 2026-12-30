//! Purpose:
//! Home of the PHP `fscanf` builtin: its single-source registry declaration and semantic target.
//!
//! Called from:
//! - Checker, EIR, optimizer, ownership, and callable consumers through `crate::registry`.
//!
//! Key details:
//! - `check` calls `ensure_stream_resource` on the stream argument for validation and
//!   returns `Array<Str>` reflecting the 2-argument form that returns matched fields.
//!   `returns: Mixed` is used because `Array<Str>` cannot be expressed through the
//!   scalar `returns:` field. Arguments are pre-inferred by the registry before the
//!   hook runs.
//! - The variadic `vars` parameter is accepted but the by-ref output form is not yet
//!   supported (mirroring `sscanf()`).

use crate::spec::BuiltinCheckCtx;
use elephc_core::errors::CompileError;
use elephc_core::value_model::PhpType;

builtin! {
    contract: "fscanf",
    check: check,
    semantics: crate::semantics::runtime_fn_semantics(
        elephc_ir::RuntimeFnId::Fscanf,
    ),
}

/// Validates the stream argument and returns `Array<Str>` for the matched-fields result.
fn check(cx: &mut BuiltinCheckCtx) -> Result<PhpType, CompileError> {
    crate::checker_builtins::io::common::ensure_stream_resource(
        cx.checker,
        cx.name,
        &cx.args[0],
        cx.env,
    )?;
    Ok(PhpType::Array(Box::new(PhpType::Str)))
}
