//! Purpose:
//! Declarative eval registry entry for `md5_file`.
//!
//! Called from:
//! - `crate::interpreter::builtins::string`.
//!
//! Key details:
//! - A file that does not open raises PHP's warning and yields `false`.

eval_builtin! {
    contract: "md5_file",
    area: String,
    direct: HashExtended,
    values: HashExtended,
}

use super::super::super::*;
use super::hash_support::*;

/// Applies PHP `md5_file($filename, $binary = false)`.
pub(in crate::interpreter) fn eval_md5_file_result(
    evaluated_args: &[RuntimeCellHandle],
    context: &mut ElephcEvalContext,
    values: &mut impl RuntimeValueOps,
) -> Result<RuntimeCellHandle, EvalStatus> {
    let (filename, binary) = match evaluated_args {
        [filename] => (*filename, false),
        [filename, binary] => (*filename, values.truthy(*binary)?),
        _ => return Err(EvalStatus::RuntimeFatal),
    };
    let data = match eval_hash_read_file("md5_file", 1, filename, context, values)? {
        EvalHashFile::Data(data) => data,
        EvalHashFile::OpenFailed => return values.bool_value(false),
        // ext/standard keeps the digest of the bytes it read before the failure: none.
        EvalHashFile::ReadFailed => {
            eval_hash_read_failed("md5_file", context, values)?;
            Vec::new()
        }
    };
    let raw = eval_hash_spec_digest(b"md5", &data)?;
    super::hash::eval_format_digest_result(&raw, binary, values)
}
