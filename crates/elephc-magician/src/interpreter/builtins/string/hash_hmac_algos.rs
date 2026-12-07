//! Purpose:
//! Declarative eval registry entry for `hash_hmac_algos`.
//!
//! Called from:
//! - `crate::interpreter::builtins::string`.
//!
//! Key details:
//! - The list is `elephc_crypto::ALGOS` without the checksums, which cannot key an HMAC.

eval_builtin! {
    contract: "hash_hmac_algos",
    area: String,
    direct: HashExtended,
    values: HashExtended,
}

use super::super::super::*;

/// Returns the algorithms `hash_hmac()` accepts, in `hash_algos()` order.
pub(in crate::interpreter) fn eval_hash_hmac_algos_result(
    evaluated_args: &[RuntimeCellHandle],
    values: &mut impl RuntimeValueOps,
) -> Result<RuntimeCellHandle, EvalStatus> {
    if !evaluated_args.is_empty() {
        return Err(EvalStatus::RuntimeFatal);
    }
    let names: Vec<&str> = elephc_crypto::ALGOS
        .iter()
        .copied()
        .filter(|name| elephc_crypto::is_cryptographic(name))
        .collect();
    super::hash_algos::eval_static_string_array_result(&names, values)
}
