//! Purpose:
//! Home of the PHP `sort` builtin: its single-source registry declaration and semantic target.
//!
//! Called from:
//! - Checker, EIR, optimizer, ownership, and callable consumers through `crate::builtins::registry`.
//!
//! Key details:
//! - The golden signature is `first_param_ref(fixed(["array"]))`: exactly 1 argument,
//!   the `array` param is by-reference. The `ref` marker is mandatory — it is what makes
//!   by-reference mutation lower correctly (ir_lower reads `ref_params` from the registry sig).
//! - Concrete and declared PHP arrays are accepted; boxed sorting retains the scalar-only guard.

use crate::builtins::spec::BuiltinCheckCtx;
use crate::errors::CompileError;
use crate::types::PhpType;

builtin! {
    contract: "sort",
    check: check,
    semantics: crate::builtins::semantics::runtime_fn_semantics(
        crate::ir::RuntimeFnId::Sort,
    ),
}

/// Validates the argument type for a `sort` call.
///
/// Accepts concrete and declared PHP arrays. Arity (exactly 1) is
/// pre-validated by the registry. Returns `Ok(PhpType::Void)` on success.
fn check(cx: &mut BuiltinCheckCtx) -> Result<PhpType, CompileError> {
    let ty = cx.checker.infer_type(&cx.args[0], cx.env)?;
    if matches!(ty, PhpType::Array(_) | PhpType::AssocArray { .. }) || ty.is_php_array() {
        return Ok(PhpType::Void);
    }
    // php defers the argument TypeError of these internal functions to run time; a
    // statically-decidable mismatch is recorded as a runtime throw site, and `mixed`
    // is judged at run time.
    if matches!(ty, PhpType::Mixed | PhpType::Never | PhpType::Void) {
        return Ok(PhpType::Void);
    }
    let message = format!(
        "{}(): Argument #1 ($array) must be of type array, {} given",
        cx.name,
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
    Ok(PhpType::Void)
}
