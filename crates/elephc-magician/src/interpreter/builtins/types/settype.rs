//! Purpose:
//! Eval registry entry and implementation for `settype`.
//!
//! Called from:
//! - `crate::interpreter::builtins::hooks`.
//!
//! Key details:
//! - Direct calls preserve the writable first argument target and write the
//!   converted value back after source-order argument evaluation.

use super::super::super::*;

eval_builtin! {
    contract: "settype",
    area: Types,
    direct: none,
    values: Settype,
}

/// Keeps direct settype operands and reference receivers owned through conversion and writeback.
pub(in crate::interpreter) fn eval_builtin_settype_call(
    args: &[EvalCallArg], context: &mut ElephcEvalContext, scope: &mut ElephcEvalScope,
    values: &mut impl RuntimeValueOps,
) -> Result<RuntimeCellHandle, EvalStatus> {
    let modes = CallArgumentModes::for_builtin("settype");
    with_eval_call_arguments_with_modes(args, &modes, context, scope, values, |args, context, _, values| {
        let (value, target, type_name) = bind_settype_arguments(args)?;
        let Some(converted) = eval_settype_cast_value(value, type_name, Some(context), values)? else {
            return values.bool_value(false);
        };
        // The writer consumes the converted owner for every target, on success and rejection.
        let ownership = matches!(&target, EvalReferenceTarget::Variable { .. })
            .then_some(ScopeCellOwnership::Owned);
        eval_write_direct_ref_target(&target, converted, context, values, ownership)?;
        values.bool_value(true)
    })
}

/// Binds already evaluated named or positional operands without repeating PHP side effects.
fn bind_settype_arguments(
    args: Vec<EvaluatedCallArg>,
) -> Result<(RuntimeCellHandle, EvalReferenceTarget, RuntimeCellHandle), EvalStatus> {
    let mut variable = None;
    let mut type_name = None;
    let mut positional = 0;
    for arg in args {
        let parameter = if let Some(name) = arg.name.as_deref() { name } else {
            let name = match positional { 0 => "var", 1 => "type", _ => return Err(EvalStatus::RuntimeFatal) };
            positional += 1;
            name
        };
        match parameter {
            "var" if variable.is_none() => {
                variable = Some((arg.value, arg.ref_target.ok_or(EvalStatus::RuntimeFatal)?));
            }
            "type" if type_name.is_none() => type_name = Some(arg.value),
            _ => return Err(EvalStatus::RuntimeFatal),
        }
    }
    let (value, target) = variable.ok_or(EvalStatus::RuntimeFatal)?;
    Ok((value, target, type_name.ok_or(EvalStatus::RuntimeFatal)?))
}

/// Dispatches by-value `settype()` callable calls after argument binding.
pub(in crate::interpreter) fn eval_settype_values_result(
    evaluated_args: &[RuntimeCellHandle],
    values: &mut impl RuntimeValueOps,
) -> Result<RuntimeCellHandle, EvalStatus> {
    let [value, type_name] = evaluated_args else {
        return Err(EvalStatus::RuntimeFatal);
    };
    eval_settype_value_result(*value, *type_name, values)
}

/// Applies the eval-supported `settype()` scalar target conversion.
///
/// The writable paths pass their `context` so an object converts exactly as a cast does: through
/// `__toString()` or an `Error` for `string`, and with a warning for a number.
pub(in crate::interpreter) fn eval_settype_cast_value(
    value: RuntimeCellHandle,
    type_name: RuntimeCellHandle,
    context: Option<&mut ElephcEvalContext>,
    values: &mut impl RuntimeValueOps,
) -> Result<Option<RuntimeCellHandle>, EvalStatus> {
    let type_name = values.string_bytes(type_name)?;
    let type_name = String::from_utf8_lossy(&type_name).to_ascii_lowercase();
    let target = match type_name.as_str() {
        "bool" | "boolean" => EvalCastType::Bool,
        "float" | "double" => EvalCastType::Float,
        "int" | "integer" => EvalCastType::Int,
        "string" => EvalCastType::String,
        _ => return Ok(None),
    };
    let converted = match context {
        Some(context) => eval_cast_value(&target, value, context, values)?,
        None => match target {
            EvalCastType::Bool => values.cast_bool(value)?,
            EvalCastType::Float => values.cast_float(value)?,
            EvalCastType::String => values.cast_string(value)?,
            _ => values.cast_int(value)?,
        },
    };
    Ok(Some(converted))
}

/// Evaluates by-value `settype()` callable dispatch without mutating the source argument.
pub(in crate::interpreter) fn eval_settype_value_result(
    value: RuntimeCellHandle,
    type_name: RuntimeCellHandle,
    values: &mut impl RuntimeValueOps,
) -> Result<RuntimeCellHandle, EvalStatus> {
    values.warning("settype(): Argument #1 ($var) must be passed by reference, value given")?;
    if let Some(converted) = eval_settype_cast_value(value, type_name, None, values)? {
        values.release(converted)?;
        return values.bool_value(true);
    }
    values.bool_value(false)
}
