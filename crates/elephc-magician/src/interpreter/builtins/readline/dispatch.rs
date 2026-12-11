//! Purpose:
//! Forwards eval calls of the `readline*` builtins to the compiled readline prelude the
//! host program registered, in every call shape eval has.
//!
//! Called from:
//! - Source-level dispatch (`eval_builtin_readline_call`), declarative direct hooks
//!   (`eval_builtin_readline_expr_call`) and by-value callable dispatch
//!   (`eval_readline_values_result`).
//!
//! Key details:
//! - Every readline function is an ordinary prelude function the host registered as a
//!   native function, so named arguments bind by the host signature.
//! - Without the bridge, `readline()` falls back to a plain line read: the prompt goes
//!   through eval's output, the line comes back without its `"\n"` and EOF is `false`.
//!   Every other name raises PHP's catchable `Error: Call to undefined function name()`.

use super::*;

/// Returns whether `name` is one of the readline surface's PHP-visible builtins.
pub(in crate::interpreter) fn eval_readline_builtin_name(name: &str) -> bool {
    elephc_builtin_contract::lookup(name)
        .is_some_and(|contract| contract.module == elephc_builtin_contract::PhpModule::Readline)
}

/// Reports whether a readline function is callable in the host.
///
/// `function_exists()` uses this to agree with the compiled program: the contract exists
/// in the shared catalog, but the name is only callable when the host injected the
/// prelude. `readline()` itself always exists, through the plain fallback.
pub(in crate::interpreter) fn eval_readline_builtin_linked(
    context: &ElephcEvalContext,
    name: &str,
) -> bool {
    !eval_readline_builtin_name(name)
        || name.eq_ignore_ascii_case("readline")
        || context.native_function(&name.to_ascii_lowercase()).is_some()
}

/// Returns whether the host program registered the compiled readline prelude.
pub(in crate::interpreter) fn eval_readline_bridge_linked(context: &ElephcEvalContext) -> bool {
    context.native_function("readline_info").is_some()
}

/// Returns whether `name` is the readline extension loaded into this eval context.
pub(in crate::interpreter) fn eval_readline_bridge_extension(
    name: &str,
    context: &ElephcEvalContext,
) -> bool {
    name.eq_ignore_ascii_case("readline") && eval_readline_bridge_linked(context)
}

/// Forwards evaluated arguments through the shared named/positional native binder.
fn forward(
    name: &str,
    args: Vec<EvaluatedCallArg>,
    context: &mut ElephcEvalContext,
    values: &mut impl RuntimeValueOps,
) -> Result<RuntimeCellHandle, EvalStatus> {
    let Some(function) = context.native_function(&name.to_ascii_lowercase()) else {
        if name.eq_ignore_ascii_case("readline") {
            return plain_readline(&args, context, values);
        }
        return eval_throw_error(&format!("Call to undefined function {name}()"), context, values);
    };
    let bound = bind_evaluated_native_function_args(&function, args, context, values)?;
    eval_native_function_with_values(function, bound, context, values)
}

/// Runs `readline([prompt])` without the bridge: prints the prompt and reads one line.
fn plain_readline(
    args: &[EvaluatedCallArg],
    context: &mut ElephcEvalContext,
    values: &mut impl RuntimeValueOps,
) -> Result<RuntimeCellHandle, EvalStatus> {
    if args.len() > 1 {
        return eval_throw_argument_count_error(
            &format!("readline() expects at most 1 argument, {} given", args.len()),
            context,
            values,
        );
    }
    if let Some(arg) = args.first() {
        if let Some(parameter) = arg.name.as_deref().filter(|name| *name != "prompt") {
            return eval_throw_error(&format!("Unknown named parameter ${parameter}"), context, values);
        }
        values.echo(arg.value)?;
    }
    eval_plain_readline_line(values)
}

/// Reads one line from host stdin: the line without its `"\n"`, or `false` at EOF.
///
/// Only the `"\n"` is removed, so `"abc\r\n"` reads as `"abc\r"`, as with a GNU
/// Readline build reading redirected input; a last line without a newline is returned
/// whole.
pub(in crate::interpreter) fn eval_plain_readline_line(
    values: &mut impl RuntimeValueOps,
) -> Result<RuntimeCellHandle, EvalStatus> {
    use std::io::BufRead;
    let mut line = Vec::new();
    let read = std::io::stdin()
        .lock()
        .read_until(b'\n', &mut line)
        .map_err(|_| EvalStatus::RuntimeFatal)?;
    if read == 0 {
        return values.bool_value(false);
    }
    if line.last() == Some(&b'\n') {
        line.pop();
    }
    values.string_bytes_value(&line)
}

/// Keeps named arguments intact when forwarding an eval source call.
pub(in crate::interpreter) fn eval_builtin_readline_call(
    name: &str,
    args: &[EvalCallArg],
    context: &mut ElephcEvalContext,
    scope: &mut ElephcEvalScope,
    values: &mut impl RuntimeValueOps,
) -> Result<RuntimeCellHandle, EvalStatus> {
    with_eval_call_arguments(args, context, scope, values, |evaluated, context, _, values| {
        forward(name, evaluated, context, values)
    })
}

/// Evaluates positional expression hooks when registry dispatch is invoked directly.
pub(in crate::interpreter) fn eval_builtin_readline_expr_call(
    name: &str,
    args: &[EvalExpr],
    context: &mut ElephcEvalContext,
    scope: &mut ElephcEvalScope,
    values: &mut impl RuntimeValueOps,
) -> Result<RuntimeCellHandle, EvalStatus> {
    let args = args.iter().cloned().map(EvalCallArg::positional).collect::<Vec<_>>();
    eval_builtin_readline_call(name, &args, context, scope, values)
}

/// Evaluates an already-bound callable readline invocation by value.
pub(in crate::interpreter) fn eval_readline_values_result(
    name: &str,
    evaluated_args: &[RuntimeCellHandle],
    context: &mut ElephcEvalContext,
    values: &mut impl RuntimeValueOps,
) -> Result<RuntimeCellHandle, EvalStatus> {
    let evaluated = evaluated_args
        .iter()
        .copied()
        .map(|value| EvaluatedCallArg {
            source_type: None,
            evaluation_owner: None,
            name: None,
            value,
            ref_target: None,
        })
        .collect();
    forward(name, evaluated, context, values)
}
