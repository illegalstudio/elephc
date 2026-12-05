//! Purpose:
//! Declarative eval registry entry for `hash_pbkdf2`.
//!
//! Called from:
//! - `crate::interpreter::builtins::string`.
//!
//! Key details:
//! - `$options` only configures non-cryptographic algorithms, which PBKDF2 refuses, so
//!   an array is accepted and has no effect, as in php-src. Anything else is PHP's
//!   `TypeError`, raised while the arguments are parsed, before the algorithm is looked at.

eval_builtin! {
    contract: "hash_pbkdf2",
    area: String,
    direct: HashExtended,
    values: HashExtended,
}

use super::super::super::*;
use super::hash_support::*;

/// Applies PHP `hash_pbkdf2($algo, $password, $salt, $iterations, $length = 0,
/// $binary = false, $options = [])`.
pub(in crate::interpreter) fn eval_hash_pbkdf2_result(
    evaluated_args: &[RuntimeCellHandle],
    context: &mut ElephcEvalContext,
    values: &mut impl RuntimeValueOps,
) -> Result<RuntimeCellHandle, EvalStatus> {
    if !(4..=7).contains(&evaluated_args.len()) {
        return Err(EvalStatus::RuntimeFatal);
    }
    eval_hash_options_type("hash_pbkdf2", 7, evaluated_args.get(6).copied(), context, values)?;
    let algo = values.string_bytes(evaluated_args[0])?;
    let name = eval_hash_algo("hash_pbkdf2", &algo, true, context, values)?;
    let password = values.string_bytes(evaluated_args[1])?;
    let salt = values.string_bytes(evaluated_args[2])?;
    let iterations = eval_int_value(evaluated_args[3], values)?;
    let length = match evaluated_args.get(4) {
        Some(length) => eval_int_value(*length, values)?,
        None => 0,
    };
    let binary = match evaluated_args.get(5) {
        Some(binary) => values.truthy(*binary)?,
        None => false,
    };
    if iterations <= 0 {
        return eval_throw_builtin_value_error(
            "hash_pbkdf2(): Argument #4 ($iterations) must be greater than 0",
            context,
            values,
        );
    }
    if length < 0 {
        return eval_throw_builtin_value_error(
            "hash_pbkdf2(): Argument #5 ($length) must be greater than or equal to 0",
            context,
            values,
        );
    }
    // The compiled bridge refuses a derived key past `MAX_OUTPUT` instead of attempting
    // the allocation; the same ceiling applies here.
    let derived = usize::try_from(length)
        .ok()
        .filter(|length| *length <= elephc_crypto::MAX_OUTPUT)
        .and_then(|length| {
            elephc_crypto::kdf::pbkdf2(
                name,
                &password,
                &salt,
                iterations.unsigned_abs(),
                length,
                binary,
            )
        });
    match derived {
        Some(bytes) => values.string_bytes_value(&bytes),
        None => eval_throw_builtin_value_error(
            "hash_pbkdf2(): Argument #5 ($length) is too large",
            context,
            values,
        ),
    }
}
