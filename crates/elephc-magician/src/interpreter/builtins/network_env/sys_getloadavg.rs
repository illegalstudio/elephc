//! Eval binding for PHP `sys_getloadavg()`.

use super::*;

eval_builtin! {
    contract: "sys_getloadavg",
    area: NetworkEnv,
    direct: NetworkEnv,
    values: NetworkEnv,
}

/// Rejects arguments before evaluating the host's current load averages.
pub(in crate::interpreter) fn eval_builtin_sys_getloadavg(
    args: &[EvalExpr],
    values: &mut impl RuntimeValueOps,
) -> Result<RuntimeCellHandle, EvalStatus> {
    if !args.is_empty() {
        return Err(EvalStatus::RuntimeFatal);
    }
    eval_sys_getloadavg_result(values)
}

/// Checks the evaluated call's arity before reading the host load averages.
pub(in crate::interpreter) fn eval_sys_getloadavg_declared_values_result(
    evaluated_args: &[RuntimeCellHandle],
    values: &mut impl RuntimeValueOps,
) -> Result<RuntimeCellHandle, EvalStatus> {
    if !evaluated_args.is_empty() {
        return Err(EvalStatus::RuntimeFatal);
    }
    eval_sys_getloadavg_result(values)
}

/// Returns up to three floating-point load averages, or PHP false when libc fails.
pub(in crate::interpreter) fn eval_sys_getloadavg_result(
    values: &mut impl RuntimeValueOps,
) -> Result<RuntimeCellHandle, EvalStatus> {
    let mut samples = [0.0_f64; 3];
    // libc writes at most three doubles into the stack-owned sample buffer.
    let count = unsafe { libc::getloadavg(samples.as_mut_ptr(), samples.len() as libc::c_int) };
    if count < 0 {
        return values.bool_value(false);
    }
    let mut result = values.assoc_new(count as usize)?;
    for (index, sample) in samples.into_iter().take(count as usize).enumerate() {
        let key = values.int(index as i64)?;
        let value = values.float(sample)?;
        result = values.array_set(result, key, value)?;
    }
    Ok(result)
}
