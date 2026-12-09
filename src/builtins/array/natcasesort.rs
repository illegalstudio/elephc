//! Purpose:
//! Home of the PHP `natcasesort` builtin: its single-source registry declaration and semantic target.
//!
//! Called from:
//! - Checker, EIR, optimizer, ownership, and callable consumers through `crate::builtins::registry`.
//!
//! Key details:
//! - The golden signature is `first_param_ref(fixed(["array"]))`: exactly 1 argument,
//!   the `array` param is by-reference. The `ref` marker is mandatory — it is what makes
//!   by-reference mutation lower correctly (ir_lower reads `ref_params` from the registry sig).
//! - `check` requires the argument be an Array or AssocArray, returning Bool.
//! - `PreservePackedKeys` promotes a packed list of integers. Case does not affect
//!   those values, so the hash value sort keeps the keys.

use crate::builtins::spec::BuiltinCheckCtx;
use crate::errors::CompileError;
use crate::types::PhpType;

builtin! {
    contract: "natcasesort",
    check: check,
    semantics: crate::builtins::semantics::with_argument_lowering(
        crate::builtins::semantics::runtime_fn_semantics(crate::ir::RuntimeFnId::Natcasesort),
        crate::builtins::semantics::BuiltinArgumentLowering::PreservePackedKeys,
    ),
}

/// Validates the argument type for a `natcasesort` call.
///
/// Requires the argument be an indexed or associative array. Arity (exactly 1) is
/// pre-validated by the registry. Returns `Ok(PhpType::Bool)` on success.
fn check(cx: &mut BuiltinCheckCtx) -> Result<PhpType, CompileError> {
    let ty = cx.checker.infer_type(&cx.args[0], cx.env)?;
    // A gradual array is sorted by `crate::natsort_gradual_prelude`, which the call is routed to.
    if !crate::types::checker::builtins::arrays::array_arg_is_gradually_acceptable(&ty)
        && !ty.is_php_array()
    {
        return Err(CompileError::new(cx.span, &format!("{}() argument must be array", cx.name)));
    }
    Ok(PhpType::Bool)
}
