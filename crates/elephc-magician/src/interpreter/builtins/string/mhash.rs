//! Purpose:
//! Declarative eval registry entry for `mhash`.
//!
//! Called from:
//! - `crate::interpreter::builtins::string`.
//!
//! Key details:
//! - A non-null key selects HMAC, even an empty one; a checksum algorithm then throws.

eval_builtin! {
    contract: "mhash",
    area: String,
    direct: HashExtended,
    values: HashExtended,
}

use super::super::super::*;
use super::hash_support::*;

/// Applies PHP `mhash($algo, $data, $key = null)`: the raw digest, or the raw HMAC when
/// a key is given.
pub(in crate::interpreter) fn eval_mhash_result(
    evaluated_args: &[RuntimeCellHandle],
    context: &mut ElephcEvalContext,
    values: &mut impl RuntimeValueOps,
) -> Result<RuntimeCellHandle, EvalStatus> {
    let (algo, data, key) = match evaluated_args {
        [algo, data] => (*algo, *data, None),
        [algo, data, key] => (*algo, *data, Some(*key)),
        _ => return Err(EvalStatus::RuntimeFatal),
    };
    eval_mhash_deprecation("mhash", context, values)?;
    let id = eval_int_value(algo, values)?;
    let Some(name) = elephc_crypto::mhash::algorithm(id) else {
        return values.bool_value(false);
    };
    let data = values.string_bytes(data)?;
    let key = match key {
        Some(key) if !values.is_null(key)? => Some(values.string_bytes(key)?),
        _ => None,
    };
    let spec = match key {
        Some(key) => {
            let name = eval_hash_algo("mhash", name.as_bytes(), true, context, values)?;
            eval_hash_hmac_spec(name, &key)
        }
        None => name.as_bytes().to_vec(),
    };
    values.string_bytes_value(&eval_hash_spec_digest(&spec, &data)?)
}
