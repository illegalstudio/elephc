//! Purpose:
//! Home of the PHP `stream_context_create` builtin: its single-source registry declaration and semantic target.
//!
//! Called from:
//! - Checker, EIR, optimizer, ownership, and callable consumers through `crate::builtins::registry`.
//!
//! Key details:
//! - `check` returns `PhpType::stream_resource()` which is not scalar-expressible, so
//!   `returns: Mixed` is used and the hook overrides the return type.
//! - Arguments are pre-inferred by the registry before the hook runs; the hook does NOT
//!   re-infer them.

use crate::builtins::spec::BuiltinCheckCtx;
use crate::errors::CompileError;
use crate::types::PhpType;

builtin! {
    contract: "stream_context_create",
    check: check,
    semantics: crate::builtins::semantics::runtime_fn_semantics(
        crate::ir::RuntimeFnId::StreamContextCreate,
    ),
}

/// Returns the boxed `stream_resource()|bool` type of `stream_context_create`.
///
/// Every context is a heap record of its own (see `__rt_stream_context_new`), so the result is a
/// refcounted Mixed resource cell whose last drop frees the record, exactly like an `fopen()`
/// result. php never answers `false` here; the union only says the value is boxed. The default
/// context (`stream_context_get_default()`) stays an unboxed resource payload.
fn check(cx: &mut BuiltinCheckCtx) -> Result<PhpType, CompileError> {
    Ok(cx.checker.normalize_union_type(vec![
        PhpType::stream_resource(),
        PhpType::Bool,
    ]))
}
