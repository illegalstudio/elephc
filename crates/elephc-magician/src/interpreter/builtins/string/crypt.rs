//! Purpose:
//! Declarative eval registry entry for `crypt`.
//!
//! Called from:
//! - `crate::interpreter::builtins::string`.
//!
//! Key details:
//! - The hash comes from `elephc_crypto::crypt::crypt`, the function compiled programs reach
//!   through `__rt_crypt`, so `eval()` and compiled code answer alike.

eval_builtin! {
    contract: "crypt",
    area: String,
    direct: Crypt,
    values: Crypt,
}

use super::super::super::*;

/// Evaluates PHP's `crypt(...)` over two eval expressions.
pub(in crate::interpreter) fn eval_builtin_crypt(
    args: &[EvalExpr],
    context: &mut ElephcEvalContext,
    scope: &mut ElephcEvalScope,
    values: &mut impl RuntimeValueOps,
) -> Result<RuntimeCellHandle, EvalStatus> {
    let [password, salt] = args else {
        return Err(EvalStatus::RuntimeFatal);
    };
    let password = eval_expr(password, context, scope, values)?;
    let salt = eval_expr(salt, context, scope, values)?;
    eval_crypt_result(password, salt, values)
}

/// Hashes two converted strings with PHP `crypt()` semantics.
pub(in crate::interpreter) fn eval_crypt_result(
    password: RuntimeCellHandle,
    salt: RuntimeCellHandle,
    values: &mut impl RuntimeValueOps,
) -> Result<RuntimeCellHandle, EvalStatus> {
    let password = values.string_bytes(password)?;
    let salt = values.string_bytes(salt)?;
    values.string_bytes_value(&elephc_crypto::crypt::crypt(&password, &salt))
}
