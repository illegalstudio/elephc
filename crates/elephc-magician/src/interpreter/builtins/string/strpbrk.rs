//! Purpose:
//! Declarative eval registry entry and implementation for `strpbrk`.
//!
//! Called from:
//! - `crate::interpreter::builtins::string`.
//!
//! Key details:
//! - The search is byte-wise over a 256-entry membership table, so NUL and high bytes are
//!   ordinary set members, as in php-src.
//! - An empty `$characters` is php-src's catchable `ValueError`, raised through eval's
//!   pending-throw state so `catch (ValueError $e)` behaves as it does under the compiler.

eval_builtin! {
    contract: "strpbrk",
    area: String,
    direct: Strpbrk,
    values: Strpbrk,
}

use super::super::super::*;

/// Evaluates PHP `strpbrk(...)` over one subject and its character set.
pub(in crate::interpreter) fn eval_builtin_strpbrk(
    args: &[EvalExpr],
    context: &mut ElephcEvalContext,
    scope: &mut ElephcEvalScope,
    values: &mut impl RuntimeValueOps,
) -> Result<RuntimeCellHandle, EvalStatus> {
    let [subject, characters] = args else { return Err(EvalStatus::RuntimeFatal) };
    let subject = eval_expr(subject, context, scope, values)?;
    let characters = eval_expr(characters, context, scope, values)?;
    eval_strpbrk_result(subject, characters, context, values)
}

/// Returns the suffix of `subject` starting at its first byte found in `characters`, or
/// `false` when none occurs. An empty `characters` schedules PHP's `ValueError`.
pub(in crate::interpreter) fn eval_strpbrk_result(
    subject: RuntimeCellHandle,
    characters: RuntimeCellHandle,
    context: &mut ElephcEvalContext,
    values: &mut impl RuntimeValueOps,
) -> Result<RuntimeCellHandle, EvalStatus> {
    let subject = values.string_bytes(subject)?;
    let characters = values.string_bytes(characters)?;
    if characters.is_empty() {
        let exception = values.new_object("ValueError")?;
        let message = values.string("strpbrk(): Argument #2 ($characters) must be a non-empty string")?;
        let code = values.int(0)?;
        values.construct_object(exception, vec![message, code])?;
        context.set_pending_throw(exception);
        return Err(EvalStatus::UncaughtThrowable);
    }
    let mut set = [false; 256];
    for &byte in characters.iter() { set[byte as usize] = true; }
    match subject.iter().position(|byte| set[*byte as usize]) {
        Some(index) => values.string_bytes_value(&subject[index..]),
        None => values.bool_value(false),
    }
}
