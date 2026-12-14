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
    with_eval_operands(&[subject, characters], context, scope, values, |args, context, _, values| {
        eval_strpbrk_result(args[0], args[1], context, values)
    })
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
        return eval_throw_builtin_value_error(
            "strpbrk(): Argument #2 ($characters) must be a non-empty string",
            context,
            values,
        );
    }
    let mut set = [false; 256];
    for &byte in characters.iter() { set[byte as usize] = true; }
    match subject.iter().position(|byte| set[*byte as usize]) {
        Some(index) => values.string_bytes_value(&subject[index..]),
        None => values.bool_value(false),
    }
}
