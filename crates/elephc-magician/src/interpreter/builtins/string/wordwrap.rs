//! Purpose:
//! Declarative eval registry entry for `wordwrap`.
//!
//! Called from:
//! - `crate::interpreter::builtins::string`.
//!
//! Key details:
//! - Runtime dispatch is declared here and implemented through the wordwrap hook.

eval_builtin! {
    contract: "wordwrap",
    area: String,
    direct: Wordwrap,
    values: Wordwrap,
}

use super::super::super::*;

/// Evaluates PHP `wordwrap(...)` over one string and optional wrapping controls.
pub(in crate::interpreter) fn eval_builtin_wordwrap(
    args: &[EvalExpr],
    context: &mut ElephcEvalContext,
    scope: &mut ElephcEvalScope,
    values: &mut impl RuntimeValueOps,
) -> Result<RuntimeCellHandle, EvalStatus> {
    match args {
        [value] => {
            with_eval_operands(&[value], context, scope, values, |operands, _, _, values| {
                eval_wordwrap_result(operands[0], None, None, None, values)
            })
        }
        [value, width] => {
            with_eval_operands(&[value, width], context, scope, values, |operands, _, _, values| {
                eval_wordwrap_result(operands[0], Some(operands[1]), None, None, values)
            })
        }
        [value, width, break_string] => {
            with_eval_operands(&[value, width, break_string], context, scope, values, |operands, _, _, values| {
                let value = operands[0];
                let width = operands[1];
                let break_string = operands[2];
                eval_wordwrap_result(value, Some(width), Some(break_string), None, values)
            })
        }
        [value, width, break_string, cut] => {
            with_eval_operands(&[value, width, break_string, cut], context, scope, values, |operands, _, _, values| {
                let value = operands[0];
                let width = operands[1];
                let break_string = operands[2];
                let cut = operands[3];
                eval_wordwrap_result(value, Some(width), Some(break_string), Some(cut), values)
            })
        }
        _ => Err(EvalStatus::RuntimeFatal),
    }
}

/// Wraps a byte string at PHP word boundaries and preserves existing newlines.
pub(in crate::interpreter) fn eval_wordwrap_result(
    value: RuntimeCellHandle,
    width: Option<RuntimeCellHandle>,
    break_string: Option<RuntimeCellHandle>,
    cut: Option<RuntimeCellHandle>,
    values: &mut impl RuntimeValueOps,
) -> Result<RuntimeCellHandle, EvalStatus> {
    let bytes = values.string_bytes(value)?;
    let width = match width {
        Some(width) => eval_int_value(width, values)?,
        None => 75,
    };
    let break_string = match break_string {
        Some(break_string) => values.string_bytes(break_string)?,
        None => b"\n".to_vec(),
    };
    if break_string.is_empty() {
        return Err(EvalStatus::RuntimeFatal);
    }
    let cut = match cut {
        Some(cut) => values.truthy(cut)?,
        None => false,
    };
    if width == 0 && cut {
        return Err(EvalStatus::RuntimeFatal);
    }
    if bytes.is_empty() {
        return values.string_bytes_value(&bytes);
    }
    let output = eval_wordwrap_bytes(&bytes, width, &break_string, cut);
    values.string_bytes_value(&output)
}

/// Applies the core PHP word-wrap scan over already converted byte slices.
pub(in crate::interpreter) fn eval_wordwrap_bytes(
    bytes: &[u8],
    width: i64,
    break_string: &[u8],
    cut: bool,
) -> Vec<u8> {
    if width < 0 && cut {
        let mut output = Vec::with_capacity(bytes.len() + (bytes.len() * break_string.len()));
        for byte in bytes {
            output.extend_from_slice(break_string);
            output.push(*byte);
        }
        return output;
    }

    let width = width.max(0) as usize;
    let mut output = Vec::with_capacity(bytes.len());
    let mut line_start = 0;
    let mut last_space = None;
    let mut index = 0;
    while index < bytes.len() {
        match bytes[index] {
            b'\n' => {
                output.extend_from_slice(&bytes[line_start..=index]);
                index += 1;
                line_start = index;
                last_space = None;
            }
            b' ' => {
                if index.saturating_sub(line_start) >= width {
                    output.extend_from_slice(&bytes[line_start..index]);
                    output.extend_from_slice(break_string);
                    index += 1;
                    line_start = index;
                    last_space = None;
                } else {
                    last_space = Some(index);
                    index += 1;
                }
            }
            _ if index.saturating_sub(line_start) >= width => {
                if let Some(space) = last_space {
                    output.extend_from_slice(&bytes[line_start..space]);
                    output.extend_from_slice(break_string);
                    line_start = space + 1;
                    last_space = None;
                } else if cut && width > 0 {
                    output.extend_from_slice(&bytes[line_start..index]);
                    output.extend_from_slice(break_string);
                    line_start = index;
                } else {
                    index += 1;
                }
            }
            _ => {
                index += 1;
            }
        }
    }
    output.extend_from_slice(&bytes[line_start..]);
    output
}
