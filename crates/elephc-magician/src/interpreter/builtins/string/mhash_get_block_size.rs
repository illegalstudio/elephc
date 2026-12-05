//! Purpose:
//! Declarative eval registry entry for `mhash_get_block_size`.
//!
//! Called from:
//! - `crate::interpreter::builtins::string`.
//!
//! Key details:
//! - Despite its name the function returns the DIGEST size, as php-src does.

eval_builtin! {
    contract: "mhash_get_block_size",
    area: String,
    direct: HashExtended,
    values: HashExtended,
}

use super::super::super::*;
use super::hash_support::*;

/// Applies PHP `mhash_get_block_size($algo)`: the digest size, or `false` for an id
/// mhash does not assign.
pub(in crate::interpreter) fn eval_mhash_get_block_size_result(
    evaluated_args: &[RuntimeCellHandle],
    context: &mut ElephcEvalContext,
    values: &mut impl RuntimeValueOps,
) -> Result<RuntimeCellHandle, EvalStatus> {
    let [algo] = evaluated_args else {
        return Err(EvalStatus::RuntimeFatal);
    };
    eval_mhash_deprecation("mhash_get_block_size", context, values)?;
    let id = eval_int_value(*algo, values)?;
    let size = elephc_crypto::mhash::algorithm(id).and_then(elephc_crypto::digest_size);
    match size.and_then(|size| i64::try_from(size).ok()) {
        Some(size) => values.int(size),
        None => values.bool_value(false),
    }
}
