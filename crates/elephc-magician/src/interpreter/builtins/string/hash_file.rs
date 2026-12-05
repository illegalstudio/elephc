//! Purpose:
//! Declarative eval registry entry for `hash_file`.
//!
//! Called from:
//! - `crate::interpreter::builtins::string`.
//!
//! Key details:
//! - Runtime dispatch is declared here and implemented through the one-shot hash hook.

eval_builtin! {
    contract: "hash_file",
    area: String,
    direct: HashOneShot,
    values: HashOneShot,
}

use super::super::super::*;
use super::super::*;

/// Evaluates PHP `hash_file(...)` over eval expressions.
pub(in crate::interpreter) fn eval_builtin_hash_file(
    args: &[EvalExpr],
    context: &mut ElephcEvalContext,
    scope: &mut ElephcEvalScope,
    values: &mut impl RuntimeValueOps,
) -> Result<RuntimeCellHandle, EvalStatus> {
    let mut evaluated_args = Vec::with_capacity(args.len());
    for arg in args {
        evaluated_args.push(eval_expr(arg, context, scope, values)?);
    }
    eval_hash_file_result(&evaluated_args, context, values)
}

/// Applies PHP `hash_file(...)` to already evaluated arguments.
///
/// The four-argument form carries `$options` and digests through a context spec, with
/// php-src's order: algorithm, filename, open, then the options.
pub(in crate::interpreter) fn eval_hash_file_result(
    evaluated_args: &[RuntimeCellHandle],
    context: &mut ElephcEvalContext,
    values: &mut impl RuntimeValueOps,
) -> Result<RuntimeCellHandle, EvalStatus> {
    let [algo, filename, binary, options] = evaluated_args else {
        return super::hash::eval_hash_one_shot_named_result("hash_file", evaluated_args, values);
    };
    let binary = values.truthy(*binary)?;
    let algo = values.string_bytes(*algo)?;
    let name = super::hash_support::eval_hash_algo("hash_file", &algo, false, context, values)?;
    let file =
        super::hash_support::eval_hash_read_file("hash_file", 2, *filename, context, values)?;
    if matches!(file, super::hash_support::EvalHashFile::OpenFailed) {
        return values.bool_value(false);
    }
    let spec =
        super::hash_support::eval_hash_spec("hash_file", name, Some(*options), context, values)?;
    let super::hash_support::EvalHashFile::Data(data) = file else {
        super::hash_support::eval_hash_read_failed("hash_file", context, values)?;
        return values.bool_value(false);
    };
    let raw = super::hash_support::eval_hash_spec_digest(&spec, &data)?;
    super::hash::eval_format_digest_result(&raw, binary, values)
}

/// Reads a local file and returns its PHP hash digest or false when it cannot be read.
pub(in crate::interpreter) fn eval_hash_file_digest_result(
    algo: RuntimeCellHandle,
    filename: RuntimeCellHandle,
    binary: bool,
    values: &mut impl RuntimeValueOps,
) -> Result<RuntimeCellHandle, EvalStatus> {
    let algo = values.string_bytes(algo)?;
    let path = eval_path_string(filename, values)?;
    match std::fs::read(path) {
        Ok(data) => super::hash::eval_hash_digest_result(&algo, &data, binary, values),
        Err(_) => values.bool_value(false),
    }
}
