//! Purpose:
//! Home of the PHP `stream_copy_to_stream` builtin: its single-source registry declaration and semantic target.
//!
//! Called from:
//! - Checker, EIR, optimizer, ownership, and callable consumers through `crate::registry`.
//!
//! Key details:
//! - `check` validates both stream resource arguments, then validates `length` (int|null) and
//!   `offset` (int) via `stream_support` helpers. Returns `Union(Int, Bool)`.
//! - `length` and `offset` are optional with defaults `null` and `-1` respectively.
//! - `returns: Mixed` is used because the union cannot be expressed through the scalar field.

use crate::spec::BuiltinCheckCtx;
use crate::io::stream_support;
use elephc_core::errors::CompileError;
use elephc_core::value_model::PhpType;
use crate::checker_builtins::io::common;

builtin! {
    contract: "stream_copy_to_stream",
    check: check,
    semantics: crate::semantics::runtime_fn_semantics(
        elephc_ir::RuntimeFnId::StreamCopyToStream,
    ),
}

/// Validates both stream resource arguments, optional length (int|null), and optional offset (int).
/// Returns `Union(Int, Bool)` reflecting PHP's false-on-failure return.
fn check(cx: &mut BuiltinCheckCtx) -> Result<PhpType, CompileError> {
    common::ensure_stream_resource(cx.checker, cx.name, &cx.args[0], cx.env)?;
    common::ensure_stream_resource(cx.checker, cx.name, &cx.args[1], cx.env)?;
    if let Some(length) = cx.args.get(2) {
        stream_support::ensure_optional_int(cx.checker, cx.name, "length", length, cx.env)?;
    }
    if let Some(offset) = cx.args.get(3) {
        stream_support::ensure_int(cx.checker, cx.name, "offset", offset, cx.env)?;
    }
    Ok(cx.checker.normalize_union_type(vec![PhpType::Int, PhpType::False]))
}
