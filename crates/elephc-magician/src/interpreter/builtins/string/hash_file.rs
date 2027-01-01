//! Purpose:
//! Declarative eval registry entry for `hash_file`.
//!
//! Called from:
//! - `crate::interpreter::builtins::string`.
//!
//! Key details:
//! - Runtime dispatch is declared here and reached through the one-shot hash hook.
//! - Every arity reads the file through `super::hash_support`, so the diagnostics of a
//!   missing file, a directory and a `file://` URL are PHP's with or without `$options`.

eval_builtin! {
    contract: "hash_file",
    area: String,
    direct: HashOneShot,
    values: HashOneShot,
}

use super::super::super::*;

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

/// Applies PHP `hash_file($algo, $filename, $binary = false, $options = [])` to already
/// evaluated arguments.
///
/// Every form reads through `hash_support`, so a missing file, a directory, a NUL byte
/// and a `file://` URL behave as in PHP whether or not `$options` is passed. The order
/// is php-src's: the type of `$options`, the algorithm, the filename, the open, the
/// options, and only then the read.
pub(in crate::interpreter) fn eval_hash_file_result(
    evaluated_args: &[RuntimeCellHandle],
    context: &mut ElephcEvalContext,
    values: &mut impl RuntimeValueOps,
) -> Result<RuntimeCellHandle, EvalStatus> {
    use super::hash_support::EvalHashFile;
    let (algo, filename, binary, options) = match evaluated_args {
        [algo, filename] => (*algo, *filename, None, None),
        [algo, filename, binary] => (*algo, *filename, Some(*binary), None),
        [algo, filename, binary, options] => (*algo, *filename, Some(*binary), Some(*options)),
        _ => return Err(EvalStatus::RuntimeFatal),
    };
    super::hash_support::eval_hash_options_type("hash_file", 4, options, context, values)?;
    let binary = match binary {
        Some(binary) => values.truthy(binary)?,
        None => false,
    };
    let algo = values.string_bytes(algo)?;
    let name = super::hash_support::eval_hash_algo("hash_file", &algo, false, context, values)?;
    let file = super::hash_support::eval_hash_read_file("hash_file", 2, filename, context, values)?;
    if matches!(file, EvalHashFile::OpenFailed) {
        return values.bool_value(false);
    }
    let spec = match super::hash_support::eval_hash_spec("hash_file", name, options, context, values)
    {
        Ok(spec) => spec,
        Err(status) => {
            if matches!(file, EvalHashFile::ReadFailed) {
                super::hash_support::eval_hash_read_failed_while_throwing(
                    "hash_file",
                    context,
                    values,
                )?;
            }
            return Err(status);
        }
    };
    let EvalHashFile::Open(mut file) = file else {
        super::hash_support::eval_hash_read_failed("hash_file", context, values)?;
        return values.bool_value(false);
    };
    let (raw, complete) = super::hash_support::eval_hash_spec_digest_file(&spec, &mut file)?;
    if !complete {
        super::hash_support::eval_hash_read_failed("hash_file", context, values)?;
        return values.bool_value(false);
    }
    super::hash::eval_format_digest_result(&raw, binary, values)
}
