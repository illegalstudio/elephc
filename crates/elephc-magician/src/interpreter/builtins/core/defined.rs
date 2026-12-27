//! Purpose:
//! Eval registry entry and implementation for `defined`.
//!
//! Called from:
//! - `crate::interpreter::builtins::core`.
//!
//! Key details:
//! - Dynamic names use `define`'s constant-name normalizer so the two builtins
//!   stay in lockstep.

use super::define::eval_constant_name;
use super::super::super::*;

eval_builtin! {
    contract: "defined",
    area: Core,
    direct: Core,
    values: Core,
}

/// Evaluates `defined(name)` against eval dynamic constant names.
pub(in crate::interpreter) fn eval_builtin_defined(
    args: &[EvalExpr],
    context: &mut ElephcEvalContext,
    scope: &mut ElephcEvalScope,
    values: &mut impl RuntimeValueOps,
) -> Result<RuntimeCellHandle, EvalStatus> {
    let [name] = args else {
        return Err(EvalStatus::RuntimeFatal);
    };
    let name = eval_expr(name, context, scope, values)?;
    let exists = eval_defined_name(name, context, values)?;
    values.bool_value(exists)
}

/// Evaluates `defined(...)` from already materialized call arguments.
pub(in crate::interpreter) fn eval_defined_result(
    evaluated_args: &[RuntimeCellHandle],
    context: &mut ElephcEvalContext,
    values: &mut impl RuntimeValueOps,
) -> Result<RuntimeCellHandle, EvalStatus> {
    let [name] = evaluated_args else {
        return Err(EvalStatus::RuntimeFatal);
    };
    let exists = eval_defined_name(*name, context, values)?;
    values.bool_value(exists)
}

/// Normalizes and probes one eval dynamic constant name.
fn eval_defined_name(
    name: RuntimeCellHandle,
    context: &mut ElephcEvalContext,
    values: &mut impl RuntimeValueOps,
) -> Result<bool, EvalStatus> {
    let name = eval_constant_name(name, values)?;
    let session = "__elephc_session_sid_is_defined";
    if name.trim_start_matches('\\') == "SID" && context.native_function(session).is_some() {
        let defined = eval_host_prelude_values_result(session, &[], context, values)?;
        let answer = values.truthy(defined)?;
        values.release(defined)?;
        return Ok(answer);
    }
    Ok(context.has_native_global_constant(&name)
        || context.has_native_user_constant(&name)
        || eval_predefined_constant_value(&name).is_some()
        || context.has_constant(&name))
}
