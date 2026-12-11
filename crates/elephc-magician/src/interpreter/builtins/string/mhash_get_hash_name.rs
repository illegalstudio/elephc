//! Purpose:
//! Declarative eval registry entry for `mhash_get_hash_name`.
//!
//! Called from:
//! - `crate::interpreter::builtins::string`.
//!
//! Key details:
//! - Names are mhash's uppercase spellings (`SHA256`), not the `hash()` names.

eval_builtin! {
    contract: "mhash_get_hash_name",
    area: String,
    direct: HashExtended,
    values: HashExtended,
}

use super::super::super::*;
use super::hash_support::*;

/// Applies PHP `mhash_get_hash_name($algo)`: the mhash name, or `false` for an id
/// mhash does not assign.
pub(in crate::interpreter) fn eval_mhash_get_hash_name_result(
    evaluated_args: &[RuntimeCellHandle],
    context: &mut ElephcEvalContext,
    values: &mut impl RuntimeValueOps,
) -> Result<RuntimeCellHandle, EvalStatus> {
    let [algo] = evaluated_args else {
        return Err(EvalStatus::RuntimeFatal);
    };
    eval_mhash_deprecation("mhash_get_hash_name", context, values)?;
    let id = eval_int_value(*algo, values)?;
    match elephc_crypto::mhash::name(id) {
        Some(name) => values.string(name),
        None => values.bool_value(false),
    }
}
