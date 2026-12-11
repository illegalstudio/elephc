//! Purpose:
//! Declarative eval registry entry for `mhash_count`.
//!
//! Called from:
//! - `crate::interpreter::builtins::string`.
//!
//! Key details:
//! - Every `mhash*()` call reports PHP's deprecation first.

eval_builtin! {
    contract: "mhash_count",
    area: String,
    direct: HashExtended,
    values: HashExtended,
}

use super::super::super::*;
use super::hash_support::*;

/// Applies PHP `mhash_count()`: the highest mhash algorithm id.
pub(in crate::interpreter) fn eval_mhash_count_result(
    evaluated_args: &[RuntimeCellHandle],
    context: &mut ElephcEvalContext,
    values: &mut impl RuntimeValueOps,
) -> Result<RuntimeCellHandle, EvalStatus> {
    if !evaluated_args.is_empty() {
        return Err(EvalStatus::RuntimeFatal);
    }
    eval_mhash_deprecation("mhash_count", context, values)?;
    values.int(elephc_crypto::mhash::count())
}
