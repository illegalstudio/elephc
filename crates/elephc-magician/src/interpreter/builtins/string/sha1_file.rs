//! Purpose:
//! Declarative eval registry entry for `sha1_file`.
//!
//! Called from:
//! - `crate::interpreter::builtins::string`.
//!
//! Key details:
//! - A file that does not open raises PHP's warning and yields `false`.

eval_builtin! {
    contract: "sha1_file",
    area: String,
    direct: HashExtended,
    values: HashExtended,
}

use super::super::super::*;
use super::hash_support::*;

/// Applies PHP `sha1_file($filename, $binary = false)`.
pub(in crate::interpreter) fn eval_sha1_file_result(
    evaluated_args: &[RuntimeCellHandle],
    context: &mut ElephcEvalContext,
    values: &mut impl RuntimeValueOps,
) -> Result<RuntimeCellHandle, EvalStatus> {
    let (filename, binary) = match evaluated_args {
        [filename] => (*filename, false),
        [filename, binary] => (*filename, values.truthy(*binary)?),
        _ => return Err(EvalStatus::RuntimeFatal),
    };
    let mut file = match eval_hash_read_file("sha1_file", 1, filename, context, values)? {
        EvalHashFile::Open(file) => file,
        EvalHashFile::OpenFailed => return values.bool_value(false),
        EvalHashFile::ReadFailed => {
            eval_hash_read_failed("sha1_file", context, values)?;
            return values.bool_value(false);
        }
    };
    let (raw, complete) = eval_hash_spec_digest_file(b"sha1", &mut file)?;
    if !complete {
        eval_hash_read_failed("sha1_file", context, values)?;
        return values.bool_value(false);
    }
    super::hash::eval_format_digest_result(&raw, binary, values)
}
