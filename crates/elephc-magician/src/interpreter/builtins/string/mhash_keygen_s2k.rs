//! Purpose:
//! Declarative eval registry entry for `mhash_keygen_s2k`.
//!
//! Called from:
//! - `crate::interpreter::builtins::string`.
//!
//! Key details:
//! - The length check precedes the algorithm lookup, and its message keeps php-src's
//!   wording.

eval_builtin! {
    contract: "mhash_keygen_s2k",
    area: String,
    direct: HashExtended,
    values: HashExtended,
}

use super::super::super::*;
use super::hash_support::*;

/// Applies PHP `mhash_keygen_s2k($algo, $password, $salt, $length)`.
pub(in crate::interpreter) fn eval_mhash_keygen_s2k_result(
    evaluated_args: &[RuntimeCellHandle],
    context: &mut ElephcEvalContext,
    values: &mut impl RuntimeValueOps,
) -> Result<RuntimeCellHandle, EvalStatus> {
    let [algo, password, salt, length] = evaluated_args else {
        return Err(EvalStatus::RuntimeFatal);
    };
    eval_mhash_deprecation("mhash_keygen_s2k", context, values)?;
    let id = eval_int_value(*algo, values)?;
    let password = values.string_bytes(*password)?;
    let salt = values.string_bytes(*salt)?;
    // php-src narrows the length to a C int before testing it.
    let bytes = eval_int_value(*length, values)? as i32;
    if bytes <= 0 {
        return eval_throw_builtin_value_error(
            "mhash_keygen_s2k(): Argument #4 ($length) must be a greater than 0",
            context,
            values,
        );
    }
    // A key past the bridge's `MAX_OUTPUT` is refused like an unknown algorithm, as the
    // compiled path does, instead of attempting the allocation.
    let length = bytes.unsigned_abs() as usize;
    let key = elephc_crypto::mhash::algorithm(id)
        .filter(|_| length <= elephc_crypto::MAX_OUTPUT)
        .and_then(|name| elephc_crypto::mhash::keygen_s2k(name, &password, &salt, length));
    match key {
        Some(key) => values.string_bytes_value(&key),
        None => values.bool_value(false),
    }
}
