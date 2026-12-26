//! Purpose:
//! Shared CSV engine for eval's `str_getcsv()`, `fgetcsv()`, and `fputcsv()`: control
//! validation, the `$escape` deprecation, php-src's record parser, and the record formatter.
//!
//! Called from:
//! - `crate::interpreter::builtins::filesystem::{fgetcsv, fputcsv}`.
//! - `crate::interpreter::builtins::string::str_getcsv`.
//!
//! Key details:
//! - Validation order follows php-src: separator, enclosure, then the escape (a ValueError
//!   when longer than one byte, or the `E_DEPRECATED` notice when omitted).
//! - The parser is a byte-for-byte port of `php_fgetcsv()` for single-byte locales: an open
//!   enclosure at a line end keeps the line end and, for streams, pulls the next line
//!   unbounded; a blank record yields `[null]`.
//! - The formatter follows `php_fputcsv()`: fields containing the separator, enclosure,
//!   escape, `\n`, `\r`, `\t`, or a space are enclosed; enclosures are doubled unless the
//!   escape byte precedes them.

use super::super::super::*;

/// Validated CSV control bytes; `escape` is `None` for PHP's empty-string escape.
#[derive(Clone, Copy)]
pub(in crate::interpreter) struct EvalCsvControls {
    pub(in crate::interpreter) separator: u8,
    pub(in crate::interpreter) enclosure: u8,
    pub(in crate::interpreter) escape: Option<u8>,
}

/// Reads one optional control argument as bytes, using `default` when it is absent.
fn eval_csv_control_bytes(
    value: Option<RuntimeCellHandle>,
    default: &[u8],
    values: &mut impl RuntimeValueOps,
) -> Result<Vec<u8>, EvalStatus> {
    match value {
        Some(value) => values.string_bytes(value),
        None => Ok(default.to_vec()),
    }
}

/// Validates the separator/enclosure/escape arguments the way php-src does.
///
/// `first_arg` is the 1-based PHP argument number of `$separator`. An omitted escape raises
/// the PHP 8.4+ deprecation after the separator and enclosure pass validation.
pub(in crate::interpreter) fn eval_csv_controls(
    name: &str,
    first_arg: usize,
    separator: Option<RuntimeCellHandle>,
    enclosure: Option<RuntimeCellHandle>,
    escape: Option<RuntimeCellHandle>,
    context: &mut ElephcEvalContext,
    values: &mut impl RuntimeValueOps,
) -> Result<EvalCsvControls, EvalStatus> {
    let separator_bytes = eval_csv_control_bytes(separator, b",", values)?;
    if separator_bytes.len() != 1 {
        return eval_throw_builtin_value_error(
            &format!("{name}(): Argument #{first_arg} ($separator) must be a single character"),
            context,
            values,
        );
    }
    let enclosure_bytes = eval_csv_control_bytes(enclosure, b"\"", values)?;
    if enclosure_bytes.len() != 1 {
        return eval_throw_builtin_value_error(
            &format!(
                "{name}(): Argument #{} ($enclosure) must be a single character",
                first_arg + 1
            ),
            context,
            values,
        );
    }
    let escape = match escape {
        Some(escape) => {
            let bytes = values.string_bytes(escape)?;
            if bytes.len() > 1 {
                return eval_throw_builtin_value_error(
                    &format!(
                        "{name}(): Argument #{} ($escape) must be empty or a single character",
                        first_arg + 2
                    ),
                    context,
                    values,
                );
            }
            bytes.first().copied()
        }
        None => {
            eval_dispatch_php_error(
                &format!(
                    "{name}(): the $escape parameter must be provided as its default value will change"
                ),
                E_DEPRECATED,
                context,
                values,
            )?;
            Some(b'\\')
        }
    };
    Ok(EvalCsvControls {
        separator: separator_bytes[0],
        enclosure: enclosure_bytes[0],
        escape,
    })
}

/// Returns the end of `bytes` without one trailing `\n`, `\r\n`, or `\r`.
fn eval_csv_trailing(bytes: &[u8]) -> usize {
    match bytes {
        [.., b'\r', b'\n'] => bytes.len() - 2,
        [.., b'\n'] | [.., b'\r'] => bytes.len() - 1,
        _ => bytes.len(),
    }
}

/// Parses one CSV record; `next_line` supplies continuation lines for an open enclosure.
///
/// Returns `None` per field for php-src's blank-record `null`.
pub(in crate::interpreter) fn eval_csv_parse(
    record: Vec<u8>,
    controls: EvalCsvControls,
    mut next_line: impl FnMut() -> Option<Vec<u8>>,
) -> Vec<Option<Vec<u8>>> {
    let mut buf = record;
    let mut limit = eval_csv_trailing(&buf);
    let mut bptr = 0;
    let mut fields = Vec::new();
    let mut first_field = true;
    loop {
        let mut field = Vec::new();
        if bptr < limit {
            let mut probe = bptr;
            while probe < buf.len()
                && buf[probe] != controls.separator
                && matches!(buf[probe], b' ' | b'\t' | b'\n' | 0x0b | 0x0c | b'\r')
            {
                probe += 1;
            }
            if probe < limit && buf[probe] == controls.enclosure {
                bptr = probe;
            }
        }
        if first_field && bptr == limit {
            fields.push(None);
            break;
        }
        first_field = false;
        let more;
        if bptr < limit && buf[bptr] == controls.enclosure {
            bptr += 1;
            let mut hunk = bptr;
            let mut state = 0;
            loop {
                if bptr >= limit {
                    if state == 2 {
                        field.extend_from_slice(&buf[hunk..bptr - 1]);
                        hunk = bptr;
                        break;
                    }
                    field.extend_from_slice(&buf[hunk..bptr]);
                    field.extend_from_slice(&buf[limit..]);
                    hunk = bptr;
                    let Some(line) = next_line().filter(|line| !line.is_empty()) else {
                        break;
                    };
                    buf = line;
                    limit = eval_csv_trailing(&buf);
                    bptr = 0;
                    hunk = 0;
                    state = 0;
                    continue;
                }
                match state {
                    1 => {
                        bptr += 1;
                        state = 0;
                    }
                    2 => {
                        if buf[bptr] != controls.enclosure {
                            field.extend_from_slice(&buf[hunk..bptr - 1]);
                            hunk = bptr;
                            break;
                        }
                        field.extend_from_slice(&buf[hunk..bptr]);
                        bptr += 1;
                        hunk = bptr;
                        state = 0;
                    }
                    _ => {
                        if buf[bptr] == controls.enclosure {
                            state = 2;
                        } else if controls.escape == Some(buf[bptr]) {
                            state = 1;
                        }
                        bptr += 1;
                    }
                }
            }
            while bptr < limit && buf[bptr] != controls.separator {
                bptr += 1;
            }
            field.extend_from_slice(&buf[hunk..bptr]);
            more = bptr < limit;
            if more {
                bptr += 1;
            }
        } else {
            let hunk = bptr;
            while bptr < limit && buf[bptr] != controls.separator {
                bptr += 1;
            }
            field.extend_from_slice(&buf[hunk..bptr]);
            field.truncate(eval_csv_trailing(&field));
            more = bptr < limit;
            if more {
                bptr += 1;
            }
        }
        fields.push(Some(field));
        if !more {
            break;
        }
    }
    fields
}

/// Builds a PHP indexed array from parsed CSV fields (`None` becomes `null`).
pub(in crate::interpreter) fn eval_csv_fields_array(
    fields: &[Option<Vec<u8>>],
    values: &mut impl RuntimeValueOps,
) -> Result<RuntimeCellHandle, EvalStatus> {
    let mut result = values.array_new(fields.len())?;
    for (index, field) in fields.iter().enumerate() {
        result = match field {
            Some(field) => super::scandir::eval_array_set_indexed_bytes(result, index, field, values)?,
            None => {
                let key = values.int(i64::try_from(index).map_err(|_| EvalStatus::RuntimeFatal)?)?;
                let null = values.null()?;
                let inserted = values.array_set(result, key, null);
                let released = values.release(key).and(values.release(null));
                let inserted = inserted?;
                released?;
                inserted
            }
        };
    }
    Ok(result)
}

/// Appends one CSV field, enclosing it only when php-src would.
fn eval_append_csv_field(output: &mut Vec<u8>, field: &[u8], controls: EvalCsvControls) {
    let needs_enclosure = field.iter().any(|byte| {
        *byte == controls.separator
            || *byte == controls.enclosure
            || controls.escape == Some(*byte)
            || matches!(*byte, b'\n' | b'\r' | b'\t' | b' ')
    });
    if !needs_enclosure {
        output.extend_from_slice(field);
        return;
    }
    output.push(controls.enclosure);
    let mut escaped = false;
    for byte in field {
        if controls.escape == Some(*byte) {
            escaped = true;
        } else if !escaped && *byte == controls.enclosure {
            output.push(controls.enclosure);
        } else {
            escaped = false;
        }
        output.push(*byte);
    }
    output.push(controls.enclosure);
}

/// Formats one PHP array as a CSV record followed by `eol`.
pub(in crate::interpreter) fn eval_format_csv_record(
    fields: RuntimeCellHandle,
    controls: EvalCsvControls,
    eol: &[u8],
    values: &mut impl RuntimeValueOps,
) -> Result<Vec<u8>, EvalStatus> {
    if !values.is_array_like(fields)? {
        return Err(EvalStatus::RuntimeFatal);
    }
    let len = values.array_len(fields)?;
    let mut output = Vec::new();
    for position in 0..len {
        if position > 0 {
            output.push(controls.separator);
        }
        let key = values.array_iter_key(fields, position)?;
        let bytes = values.array_get(fields, key).and_then(|value| {
            let bytes = values.string_bytes(value);
            let released = if value.is_borrowed() { Ok(()) } else { values.release(value) };
            bytes.and_then(|bytes| released.map(|()| bytes))
        });
        let released = values.release(key);
        eval_append_csv_field(&mut output, &bytes?, controls);
        released?;
    }
    output.extend_from_slice(eol);
    Ok(output)
}
