//! Purpose:
//! Declarative eval registry entry for `hash_hkdf`.
//!
//! Called from:
//! - `crate::interpreter::builtins::string`.
//!
//! Key details:
//! - Argument checks follow php-src's order: algorithm, key, then the length bounds.

eval_builtin! {
    contract: "hash_hkdf",
    area: String,
    direct: HashExtended,
    values: HashExtended,
}

use super::super::super::*;
use super::hash_support::*;

/// Applies PHP `hash_hkdf($algo, $key, $length = 0, $info = "", $salt = "")`.
pub(in crate::interpreter) fn eval_hash_hkdf_result(
    evaluated_args: &[RuntimeCellHandle],
    context: &mut ElephcEvalContext,
    values: &mut impl RuntimeValueOps,
) -> Result<RuntimeCellHandle, EvalStatus> {
    if !(2..=5).contains(&evaluated_args.len()) {
        return Err(EvalStatus::RuntimeFatal);
    }
    let algo = values.string_bytes(evaluated_args[0])?;
    let name = eval_hash_algo("hash_hkdf", &algo, true, context, values)?;
    let key = values.string_bytes(evaluated_args[1])?;
    let length = match evaluated_args.get(2) {
        Some(length) => eval_int_value(*length, values)?,
        None => 0,
    };
    let info = match evaluated_args.get(3) {
        Some(info) => values.string_bytes(*info)?,
        None => Vec::new(),
    };
    let salt = match evaluated_args.get(4) {
        Some(salt) => values.string_bytes(*salt)?,
        None => Vec::new(),
    };
    if key.is_empty() {
        return eval_throw_builtin_value_error(
            "hash_hkdf(): Argument #2 ($key) must not be empty",
            context,
            values,
        );
    }
    if length < 0 {
        return eval_throw_builtin_value_error(
            "hash_hkdf(): Argument #3 ($length) must be greater than or equal to 0",
            context,
            values,
        );
    }
    let limit = elephc_crypto::digest_size(name).unwrap_or(0) * elephc_crypto::kdf::HKDF_MAX_BLOCKS;
    let length = usize::try_from(length).unwrap_or(usize::MAX);
    if length > limit {
        return eval_throw_builtin_value_error(
            &format!("hash_hkdf(): Argument #3 ($length) must be less than or equal to {limit}"),
            context,
            values,
        );
    }
    match elephc_crypto::kdf::hkdf(name, &key, length, &info, &salt) {
        Some(bytes) => values.string_bytes_value(&bytes),
        None => Err(EvalStatus::RuntimeFatal),
    }
}
