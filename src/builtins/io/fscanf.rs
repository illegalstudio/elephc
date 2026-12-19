//! Purpose:
//! Home of the PHP `fscanf` builtin: its single-source registry declaration and semantic target.
//!
//! Called from:
//! - Checker, EIR, optimizer, ownership, and callable consumers through `crate::builtins::registry`.
//!
//! Key details:
//! - `check` calls `ensure_stream_resource` on the stream argument for validation and
//!   returns the matched-fields array type. `returns: Mixed` is used because a
//!   parameterized array type cannot be expressed through the scalar `returns:` field.
//!   Arguments are pre-inferred by the registry before the hook runs.
//! - **The answered type is per target.** php returns TYPED fields — `%d` an int, `%f` a
//!   float, a field the line lacks a null — which `array<string>` cannot hold. The wasm
//!   backend lowered exactly those typed fields (each conversion has its own scanner there),
//!   so on `wasm32-wasi` the check answers `array<mixed>`; every other target keeps
//!   `array<string>`, which is what the native backend answers (raw captured substrings).
//!   The target is read off the checker, the same way the date family's wasm gate does.
//! - The variadic `vars` parameter is accepted but the by-ref output form is not yet
//!   supported (mirroring `sscanf()`).

use crate::builtins::spec::BuiltinCheckCtx;
use crate::errors::CompileError;
use crate::types::PhpType;

builtin! {
    contract: "fscanf",
    check: check,
    semantics: crate::builtins::semantics::runtime_fn_semantics(
        crate::ir::RuntimeFnId::Fscanf,
    ),
}

/// Validates the stream argument and returns the matched-fields array type for the target.
fn check(cx: &mut BuiltinCheckCtx) -> Result<PhpType, CompileError> {
    crate::types::checker::builtins::io::common::ensure_stream_resource(
        cx.checker,
        cx.name,
        &cx.args[0],
        cx.env,
    )?;
    if cx.checker.target.is_wasm() {
        // The wasm backend answers php's typed fields — int, float, string, null — which
        // only a mixed element type can hold. See this crate's module comment.
        return Ok(PhpType::Array(Box::new(PhpType::Mixed)));
    }
    Ok(PhpType::Array(Box::new(PhpType::Str)))
}
