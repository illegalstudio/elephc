//! Purpose:
//! Home of the PHP `spl_object_hash` builtin: its single-source registry declaration and semantic target.
//!
//! Called from:
//! - Checker, EIR, optimizer, ownership, and callable consumers through `crate::builtins::registry`.
//!
//! Key details:
//! - A `check` hook is required to validate that the argument is an object; returns `Str`.
//! - The hash is derived from the object's heap pointer stringified via `__rt_itoa`.

use crate::builtins::spec::BuiltinCheckCtx;
use crate::errors::CompileError;
use crate::types::PhpType;

builtin! {
    contract: "spl_object_hash",
    check: check,
    semantics: crate::builtins::semantics::runtime_fn_semantics(
        crate::ir::RuntimeFnId::SplObjectHash,
    ),
}

/// Validates that the argument is an object and returns `Str`.
fn check(cx: &mut BuiltinCheckCtx) -> Result<PhpType, CompileError> {
    let ty = cx.checker.infer_type(&cx.args[0], cx.env)?;
    if matches!(ty, PhpType::Object(_)) {
        return Ok(PhpType::Str);
    }
    // php defers the argument TypeError of this internal function to run time; a
    // statically-decidable mismatch is recorded as a runtime throw site, and `mixed`
    // is judged at run time.
    if matches!(ty, PhpType::Mixed | PhpType::Never | PhpType::Void) {
        return Ok(PhpType::Str);
    }
    let message = format!(
        "spl_object_hash(): Argument #1 ($object) must be of type object, {} given",
        crate::types::checker::Checker::php_error_type_name(&ty),
    );
    crate::types::checker::record_throw_access_site(
        &mut cx.checker.throw_access_sites,
        cx.span,
        crate::types::ThrowAccessInfo {
            span: cx.span,
            kind: crate::types::ThrowAccessKind::ParamType { message },
        },
    );
    Ok(PhpType::Str)
}
