//! Purpose:
//! Shared implementation of PHP's `parse_ini_file()` and `parse_ini_string()` for eval.
//!
//! Called from:
//! - `crate::interpreter::builtins::filesystem::parse_ini_file` and `parse_ini_string`.
//!
//! Key details:
//! - The scanner and parser are `elephc-ini`, php's own grammar compiled from its sources, which
//!   compiled programs link too; this module only supplies what is runtime state: constants,
//!   the file read, warnings and the final array.
//! - The parse runs in two passes. The first lists the constant names a value mentions, this
//!   module answers each, and `finish()` re-parses with the answers.
//! - A syntax error or an invalid scanner mode warns with php's wording and answers `false`; an
//!   empty file name throws `ValueError` like php.

use super::super::super::*;
use super::file_get_contents::eval_read_path_or_wrapper_bytes;
use super::*;
use elephc_ini::{Failure, Key, Node, Session, Value};


/// Evaluates one `parse_ini_file(...)`/`parse_ini_string(...)` call from source expressions.
pub(in crate::interpreter) fn eval_parse_ini_named(
    name: &str,
    args: &[EvalExpr],
    context: &mut ElephcEvalContext,
    scope: &mut ElephcEvalScope,
    values: &mut impl RuntimeValueOps,
) -> Result<RuntimeCellHandle, EvalStatus> {
    let mut evaluated = Vec::with_capacity(args.len());
    for arg in args {
        evaluated.push(eval_expr(arg, context, scope, values)?);
    }
    eval_parse_ini_values(name, &evaluated, context, values)
}

/// Applies `parse_ini_file()`/`parse_ini_string()` to already-evaluated arguments.
pub(in crate::interpreter) fn eval_parse_ini_values(
    name: &str,
    evaluated_args: &[RuntimeCellHandle],
    context: &mut ElephcEvalContext,
    values: &mut impl RuntimeValueOps,
) -> Result<RuntimeCellHandle, EvalStatus> {
    let (subject, sections, mode) = match evaluated_args {
        [subject] => (*subject, false, 0),
        [subject, sections] => (*subject, values.truthy(*sections)?, 0),
        [subject, sections, mode] => {
            (*subject, values.truthy(*sections)?, eval_int_value(*mode, values)?)
        }
        _ => return Err(EvalStatus::RuntimeFatal),
    };
    let subject_bytes = values.string_bytes(subject)?;
    let (source, filename) = if name == "parse_ini_file" {
        let path = String::from_utf8_lossy(&subject_bytes).into_owned();
        if path.is_empty() {
            return eval_throw_builtin_exception_with_code(
                "ValueError",
                "parse_ini_file(): Argument #1 ($filename) cannot be empty",
                0,
                context,
                values,
            );
        }
        let Some(bytes) = eval_parse_ini_read(&path, context, values)? else {
            return values.bool_value(false);
        };
        (bytes, Some(subject_bytes))
    } else {
        (subject_bytes, None)
    };
    let mut session = Session::open(&source, mode, filename.as_deref());
    if let Some(failure) = session.failure() {
        let message = match failure {
            Failure::InvalidMode => "Invalid scanner mode".to_string(),
            Failure::Syntax(text) => text.clone(),
        };
        values.warning(&format!("Warning: {message}\n"))?;
        return values.bool_value(false);
    }
    let names: Vec<Vec<u8>> = session.constant_names().into_iter().map(<[u8]>::to_vec).collect();
    for (index, constant) in names.iter().enumerate() {
        let answer = eval_parse_ini_constant(constant, context, values)?;
        session.resolve(index, answer);
    }
    session.finish();
    let tree = elephc_ini::build_tree(session.events(), sections);
    eval_parse_ini_materialize(&tree, values)
}

/// Reads the file a `parse_ini_file()` call names, warning like php's open when it cannot.
fn eval_parse_ini_read(
    path: &str,
    context: &mut ElephcEvalContext,
    values: &mut impl RuntimeValueOps,
) -> Result<Option<Vec<u8>>, EvalStatus> {
    if let Some(result) = eval_user_wrapper_file_get_contents_result(path, context, values)? {
        if values.type_tag(result)? != EVAL_TAG_STRING {
            return Ok(None);
        }
        return Ok(Some(values.string_bytes(result)?));
    }
    match eval_read_path_or_wrapper_bytes(path) {
        Ok(bytes) => Ok(Some(bytes)),
        Err(_) => {
            for warning in crate::stream_wrappers::open_failure_warnings("parse_ini_file", path) {
                values.warning(&warning)?;
            }
            Ok(None)
        }
    }
}

/// Answers one constant name the parser met: its string value, or `None` when undefined.
fn eval_parse_ini_constant(
    name: &[u8],
    context: &mut ElephcEvalContext,
    values: &mut impl RuntimeValueOps,
) -> Result<Option<Vec<u8>>, EvalStatus> {
    let Ok(text) = std::str::from_utf8(name) else {
        return Ok(None);
    };
    let defined = context.has_native_global_constant(text)
        || context.has_native_user_constant(text)
        || eval_predefined_constant_value(text).is_some()
        || context.has_constant(text);
    if !defined {
        return Ok(None);
    }
    let cell = values.string_bytes_value(name)?;
    let value = eval_constant_result(&[cell], context, values)?;
    let text = values.cast_string(value)?;
    Ok(Some(values.string_bytes(text)?))
}

/// Builds the PHP array for a result tree.
fn eval_parse_ini_materialize(
    entries: &[(Key, Node)],
    values: &mut impl RuntimeValueOps,
) -> Result<RuntimeCellHandle, EvalStatus> {
    let mut array = values.assoc_new(entries.len())?;
    for (key, node) in entries {
        let key = match key {
            Key::Int(number) => values.int(*number)?,
            Key::Str(text) => values.string_bytes_value(text)?,
        };
        let value = match node {
            Node::Array(children) => eval_parse_ini_materialize(children, values)?,
            Node::Value(Value::Str(text)) => values.string_bytes_value(text)?,
            Node::Value(Value::Int(number)) => values.int(*number)?,
            Node::Value(Value::Float(number)) => values.float(*number)?,
            Node::Value(Value::Bool(flag)) => values.bool_value(*flag)?,
            Node::Value(Value::Null) => values.null()?,
        };
        array = values.array_set(array, key, value)?;
        values.release(key)?;
        values.release(value)?;
    }
    Ok(array)
}
