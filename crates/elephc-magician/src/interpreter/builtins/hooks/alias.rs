//! Purpose:
//! Forwards PHP alias builtins to the eval binding of the function they alias.
//!
//! Called from:
//! - `EvalDirectHook::Alias` and `EvalValuesHook::Alias`.
//!
//! Key details:
//! - An alias has its own shared contract, so named arguments, defaults and arity are
//!   bound against the alias signature before the call reaches this module.
//! - The forward re-enters the declarative registry under the target name, so a target
//!   served by the shared runtime ABI and a target served by an adapter behave the same.
//! - An alias whose contract carries a deprecation active for the eval profile raises PHP's
//!   `E_DEPRECATED` before the forward (`socket_set_timeout()` since PHP 8.5).

use super::super::super::{
    ElephcEvalContext, ElephcEvalScope, EvalExpr, EvalStatus, RuntimeCellHandle, RuntimeValueOps,
};
use super::super::{
    eval_declared_builtin_direct_call, eval_declared_builtin_values_call_from_scope,
    eval_dispatch_php_error, E_DEPRECATED,
};

/// Returns the builtin an alias name forwards to, or `None` for a name that is not an alias.
pub(in crate::interpreter) fn eval_builtin_alias_target(name: &str) -> Option<&'static str> {
    Some(match name {
        "diskfreespace" => "disk_free_space",
        "doubleval" => "floatval",
        "fputs" => "fwrite",
        "key_exists" => "array_key_exists",
        "pos" => "current",
        "set_file_buffer" => "stream_set_write_buffer",
        "socket_get_status" => "stream_get_meta_data",
        "socket_set_blocking" => "stream_set_blocking",
        "socket_set_timeout" => "stream_set_timeout",
        "strchr" => "strstr",
        "stream_register_wrapper" => "stream_wrapper_register",
        _ => return None,
    })
}

/// Raises `E_DEPRECATED` when the alias contract is deprecated under the active eval profile.
///
/// The message has php-src's shape: `Function <name>() is deprecated since <x.y>, <reason>`.
fn report_deprecation(
    name: &str,
    context: &mut ElephcEvalContext,
    values: &mut impl RuntimeValueOps,
) -> Result<(), EvalStatus> {
    let Some(deprecation) = elephc_builtin_contract::lookup(name).and_then(|c| c.deprecation)
    else {
        return Ok(());
    };
    let Some(since) = deprecation.since else {
        return Ok(());
    };
    if crate::eval_php_profile::eval_php_version_id() < since.version_id()
        || context.deprecations_silenced()
    {
        return Ok(());
    }
    let message = format!(
        "Function {name}() is deprecated since {}, {}",
        since.as_str(),
        deprecation.message
    );
    eval_dispatch_php_error(&message, E_DEPRECATED, context, values)?;
    Ok(())
}

/// Runs an alias call from unevaluated argument expressions through its target's binding.
pub(super) fn direct(
    name: &str,
    args: &[EvalExpr],
    context: &mut ElephcEvalContext,
    scope: &mut ElephcEvalScope,
    values: &mut impl RuntimeValueOps,
) -> Result<RuntimeCellHandle, EvalStatus> {
    let target = eval_builtin_alias_target(name).ok_or(EvalStatus::RuntimeFatal)?;
    report_deprecation(name, context, values)?;
    eval_declared_builtin_direct_call(target, args, context, scope, values)?
        .ok_or(EvalStatus::UnsupportedConstruct)
}

/// Runs an alias call from already evaluated arguments through its target's binding.
pub(super) fn from_values(
    name: &str,
    evaluated_args: &[RuntimeCellHandle],
    lexical_scope: Option<&ElephcEvalScope>,
    context: &mut ElephcEvalContext,
    values: &mut impl RuntimeValueOps,
) -> Result<RuntimeCellHandle, EvalStatus> {
    let target = eval_builtin_alias_target(name).ok_or(EvalStatus::RuntimeFatal)?;
    report_deprecation(name, context, values)?;
    eval_declared_builtin_values_call_from_scope(
        target,
        evaluated_args,
        lexical_scope,
        context,
        values,
    )?
    .ok_or(EvalStatus::UnsupportedConstruct)
}
