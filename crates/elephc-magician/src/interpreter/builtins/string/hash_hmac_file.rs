//! Purpose:
//! Declarative eval registry entry for `hash_hmac_file`.
//!
//! Called from:
//! - `crate::interpreter::builtins::string`.
//!
//! Key details:
//! - The algorithm is validated before the file is opened, as php-src does.

eval_builtin! {
    contract: "hash_hmac_file",
    area: String,
    direct: HashExtended,
    values: HashExtended,
}

use super::super::super::*;
use super::hash_support::*;

/// Applies PHP `hash_hmac_file($algo, $filename, $key, $binary = false)`.
pub(in crate::interpreter) fn eval_hash_hmac_file_result(
    evaluated_args: &[RuntimeCellHandle],
    context: &mut ElephcEvalContext,
    values: &mut impl RuntimeValueOps,
) -> Result<RuntimeCellHandle, EvalStatus> {
    let (algo, filename, key, binary) = match evaluated_args {
        [algo, filename, key] => (*algo, *filename, *key, false),
        [algo, filename, key, binary] => (*algo, *filename, *key, values.truthy(*binary)?),
        _ => return Err(EvalStatus::RuntimeFatal),
    };
    let algo = values.string_bytes(algo)?;
    let name = eval_hash_algo("hash_hmac_file", &algo, true, context, values)?;
    let data = match eval_hash_read_file("hash_hmac_file", 2, filename, context, values)? {
        EvalHashFile::Data(data) => data,
        EvalHashFile::OpenFailed => return values.bool_value(false),
        EvalHashFile::ReadFailed => {
            eval_hash_read_failed("hash_hmac_file", context, values)?;
            return values.bool_value(false);
        }
    };
    let key = values.string_bytes(key)?;
    let raw = eval_hash_spec_digest(&eval_hash_hmac_spec(name, &key), &data)?;
    super::hash::eval_format_digest_result(&raw, binary, values)
}
