//! Purpose:
//! Declarative eval registry entry and implementation for `chunk_split`.
//!
//! Called from:
//! - `crate::interpreter::builtins::string`.
//!
//! Key details:
//! - Mirrors php-src exactly, including the back-compat branch that appends the separator
//!   after the trailing partial chunk and returns a lone separator for an empty subject.
//! - A `$length` below 1 is php-src's `ValueError`, reported here as a runtime fatal.

eval_builtin! {
    contract: "chunk_split",
    area: String,
    direct: ChunkSplit,
    values: ChunkSplit,
}

use super::super::super::*;

/// Evaluates PHP `chunk_split(...)` over one subject and its optional length/separator.
pub(in crate::interpreter) fn eval_builtin_chunk_split(
    args: &[EvalExpr],
    context: &mut ElephcEvalContext,
    scope: &mut ElephcEvalScope,
    values: &mut impl RuntimeValueOps,
) -> Result<RuntimeCellHandle, EvalStatus> {
    match args {
        [subject] => {
            with_eval_operands(&[subject], context, scope, values, |operands, _, _, values| {
                eval_chunk_split_result(operands[0], None, None, values)
            })
        }
        [subject, length] => {
            with_eval_operands(&[subject, length], context, scope, values, |operands, _, _, values| {
                eval_chunk_split_result(operands[0], Some(operands[1]), None, values)
            })
        }
        [subject, length, separator] => {
            with_eval_operands(&[subject, length, separator], context, scope, values, |operands, _, _, values| {
                let subject = operands[0];
                let length = operands[1];
                let separator = operands[2];
                eval_chunk_split_result(subject, Some(length), Some(separator), values)
            })
        }
        _ => Err(EvalStatus::RuntimeFatal),
    }
}

/// Splits an already evaluated subject into fixed-size chunks joined by the separator.
pub(in crate::interpreter) fn eval_chunk_split_result(
    subject: RuntimeCellHandle,
    length: Option<RuntimeCellHandle>,
    separator: Option<RuntimeCellHandle>,
    values: &mut impl RuntimeValueOps,
) -> Result<RuntimeCellHandle, EvalStatus> {
    let bytes = values.string_bytes(subject)?;
    let length = match length {
        Some(length) => eval_int_value(length, values)?,
        None => 76,
    };
    if length < 1 {
        return Err(EvalStatus::RuntimeFatal);
    }
    let separator = match separator {
        Some(separator) => values.string_bytes(separator)?,
        None => b"\r\n".to_vec(),
    };
    let output = eval_chunk_split_bytes(&bytes, length as usize, &separator);
    values.string_bytes_value(&output)
}

/// Applies the php-src chunking rule over already converted byte slices.
///
/// One pass always runs, so an empty subject yields exactly one separator — the observable
/// effect of php-src's `chunklen > srclen` back-compat branch.
pub(in crate::interpreter) fn eval_chunk_split_bytes(
    bytes: &[u8],
    length: usize,
    separator: &[u8],
) -> Vec<u8> {
    let mut output = Vec::with_capacity(bytes.len() + separator.len());
    let mut offset = 0usize;
    loop {
        let take = length.min(bytes.len() - offset);
        output.extend_from_slice(&bytes[offset..offset + take]);
        output.extend_from_slice(separator);
        offset += take;
        if offset >= bytes.len() {
            break;
        }
    }
    output
}
