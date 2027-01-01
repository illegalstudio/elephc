//! Purpose:
//! Materializes and formats active eval callable frames for PHP backtrace builtins.
//!
//! Called from:
//! - The runtime adapter, for the trace of a Throwable created by interpreted code.
//! - `super::runtime_introspection` for `debug_backtrace()` and `debug_print_backtrace()`.
//!
//! Key details:
//! - Frame arguments are read from live activation scopes so parameter writes remain visible.
//! - Object metadata obeys `DEBUG_BACKTRACE_PROVIDE_OBJECT`, while bit two suppresses arguments.

use super::super::super::*;
use super::func_args::eval_current_function_arg;
use super::super::collection_builder::EvalArrayBuilder;
use crate::context::{EvalBacktraceFrame, EvalFunctionArgsFrame};

const DEBUG_BACKTRACE_PROVIDE_OBJECT: i64 = 1;
const DEBUG_BACKTRACE_IGNORE_ARGS: i64 = 2;

/// Materializes the active call stack as PHP backtrace frame arrays.
pub(super) fn eval_debug_backtrace(
    args: &[RuntimeCellHandle],
    context: &mut ElephcEvalContext,
    values: &mut impl RuntimeValueOps,
) -> Result<RuntimeCellHandle, EvalStatus> {
    if args.len() > 2 {
        return Err(EvalStatus::RuntimeFatal);
    }
    let options = optional_int_arg(args.first().copied(), 1, values)?;
    let limit = optional_int_arg(args.get(1).copied(), 0, values)?;
    let frames = context.backtrace_frames();
    let frame_limit = backtrace_frame_limit(limit, frames.len());
    let mut result = EvalArrayBuilder::indexed(values, frame_limit)?;
    for (position, frame) in frames.into_iter().take(frame_limit).enumerate() {
        result.index(position, |values| build_backtrace_frame(&frame, options, context, values))?;
    }
    let mut native_index = 0;
    while limit >= 0 && (limit == 0 || frame_limit + native_index < limit as usize) {
        let Some(frame) = result.values().runtime_backtrace_entry(native_index, options)? else { break };
        result.index(frame_limit + native_index, |_| Ok(frame))?;
        native_index += 1;
    }
    Ok(result.finish())
}

/// Prints every selected active frame in PHP's compact numbered form.
pub(super) fn eval_debug_print_backtrace(
    args: &[RuntimeCellHandle],
    context: &ElephcEvalContext,
    values: &mut impl RuntimeValueOps,
) -> Result<RuntimeCellHandle, EvalStatus> {
    if args.len() > 2 {
        return Err(EvalStatus::RuntimeFatal);
    }
    let options = optional_int_arg(args.first().copied(), 0, values)?;
    let limit = optional_int_arg(args.get(1).copied(), 0, values)?;
    render_backtrace(options, limit, context, values, |rendered, values| {
        let rendered = values.string(rendered)?;
        let echoed = values.echo(rendered);
        let released = values.release(rendered);
        echoed.and(released)
    })?;
    values.null()
}

/// Renders the active call stack as `Throwable::getTraceAsString()` does, closed by `{main}`.
///
/// A frame that cannot be rendered ends the list early: a trace never replaces its exception.
#[cfg(not(test))]
pub(in crate::interpreter) fn eval_throwable_trace_text(
    context: &ElephcEvalContext,
    values: &mut impl RuntimeValueOps,
) -> String {
    let mut text = String::new();
    let mut frames = 0;
    let _ = render_backtrace(0, 0, context, values, |rendered, _| {
        text.push_str(rendered);
        frames += 1;
        Ok(())
    });
    text.push_str(&format!("#{frames} {{main}}"));
    text
}

/// Passes each selected frame, interpreted ones first, to `emit` as one numbered line.
fn render_backtrace<V: RuntimeValueOps>(
    options: i64,
    limit: i64,
    context: &ElephcEvalContext,
    values: &mut V,
    mut emit: impl FnMut(&str, &mut V) -> Result<(), EvalStatus>,
) -> Result<(), EvalStatus> {
    let frames = context.backtrace_frames();
    let frame_limit = backtrace_frame_limit(limit, frames.len());
    for (index, frame) in frames.into_iter().take(frame_limit).enumerate() {
        let rendered = render_backtrace_frame(index, &frame, options, context, values)?;
        emit(&rendered, values)?;
    }
    let mut native_index = 0;
    while limit >= 0 && (limit == 0 || frame_limit + native_index < limit as usize) {
        let Some(frame) = values.runtime_backtrace_entry(native_index, options)? else { break };
        let rendered = render_native_frame(frame_limit + native_index, frame, options, context, values)?;
        values.release(frame)?;
        emit(&rendered, values)?;
        native_index += 1;
    }
    Ok(())
}

/// Formats one materialized native frame using the same scalar spellings as eval frames.
fn render_native_frame(
    index: usize,
    frame: RuntimeCellHandle,
    options: i64,
    context: &ElephcEvalContext,
    values: &mut impl RuntimeValueOps,
) -> Result<String, EvalStatus> {
    let file = native_frame_text(frame, "file", values)?;
    let line = native_frame_field(frame, "line", values)?;
    let line_number = eval_int_value(line, values)?;
    values.release(line)?;
    let function = native_frame_text(frame, "function", values)?;
    let class = native_frame_text(frame, "class", values)?;
    let call_type = native_frame_text(frame, "type", values)?;
    let mut rendered = format!("#{index} {file}({line_number}): {class}{call_type}{function}(");
    if options & DEBUG_BACKTRACE_IGNORE_ARGS == 0 {
        let args = native_frame_field(frame, "args", values)?;
        if !values.is_null(args)? {
            for position in 0..values.array_len(args)? {
                if position > 0 { rendered.push_str(", "); }
                let key = values.int(position as i64)?;
                let value = values.array_get(args, key)?;
                values.release(key)?;
                rendered.push_str(&render_backtrace_argument(value, context, values)?);
                values.release(value)?;
            }
        }
        values.release(args)?;
    }
    rendered.push_str(")\n");
    Ok(rendered)
}

/// Returns an owned optional native frame field without emitting a missing-key warning.
fn native_frame_field(frame: RuntimeCellHandle, name: &str, values: &mut impl RuntimeValueOps) -> Result<RuntimeCellHandle, EvalStatus> {
    let key = values.string(name)?;
    let exists = values.array_key_exists(key, frame)?;
    let present = values.truthy(exists)?;
    values.release(exists)?;
    let value = if present { values.array_get(frame, key)? } else { values.null()? };
    values.release(key)?;
    Ok(value)
}

/// Copies an optional native string field, treating absent class/type markers as empty.
fn native_frame_text(frame: RuntimeCellHandle, name: &str, values: &mut impl RuntimeValueOps) -> Result<String, EvalStatus> {
    let value = native_frame_field(frame, name, values)?;
    let text = if values.is_null(value)? { String::new() } else {
        String::from_utf8_lossy(&values.string_bytes(value)?).into_owned()
    };
    values.release(value)?;
    Ok(text)
}

/// Applies PHP's limit convention where zero is unlimited and a negative value selects no frames.
fn backtrace_frame_limit(limit: i64, available: usize) -> usize {
    if limit < 0 {
        0
    } else if limit == 0 {
        available
    } else {
        usize::try_from(limit).unwrap_or(usize::MAX).min(available)
    }
}

/// Builds one associative PHP backtrace frame from active eval metadata.
fn build_backtrace_frame(
    frame: &EvalBacktraceFrame,
    options: i64,
    context: &mut ElephcEvalContext,
    values: &mut impl RuntimeValueOps,
) -> Result<RuntimeCellHandle, EvalStatus> {
    let mut result = EvalArrayBuilder::assoc(values, 7)?;
    if !frame.file().is_empty() {
        result.string("file", |values| values.string(frame.file()))?;
        result.string("line", |values| values.int(frame.line()))?;
    }
    result.string("function", |values| values.string(frame.function()))?;
    if let Some(class_name) = frame.class_name() {
        result.string("class", |values| values.string(class_name))?;
    }
    if let Some(call_type) = frame.call_type() {
        result.string("type", |values| values.string(call_type))?;
    }
    if options & DEBUG_BACKTRACE_PROVIDE_OBJECT != 0 {
        if let Some(object) = frame.object() {
            result.string("object", |values| values.retain(object))?;
        }
    }
    if options & DEBUG_BACKTRACE_IGNORE_ARGS == 0 && frame.function() != "eval" {
        result.string("args", |values| build_backtrace_args(frame.arguments(), context, values))?;
    }
    Ok(result.finish())
}

/// Retains all PHP-visible arguments from one active frame into an indexed array.
fn build_backtrace_args(
    frame: &EvalFunctionArgsFrame,
    context: &mut ElephcEvalContext,
    values: &mut impl RuntimeValueOps,
) -> Result<RuntimeCellHandle, EvalStatus> {
    let mut result = EvalArrayBuilder::indexed(values, frame.actual_count())?;
    let Some(scope) = frame.scope() else {
        return Ok(result.finish());
    };
    for position in 0..frame.actual_count() {
        result.index(position, |values| {
            let value = eval_current_function_arg(position, frame, scope, values)?;
            if !frame.is_sensitive(position) { return Ok(value); }
            let object = values.new_object("SensitiveParameterValue")?;
            let initialized = eval_native_constructor_with_evaluated_args(
                "SensitiveParameterValue", object,
                vec![EvaluatedCallArg { evaluation_owner: None, name: None, value, ref_target: None }], context, values,
            );
            let released = values.release(value);
            match initialized.and(released) {
                Ok(()) => Ok(object),
                Err(status) => { let _ = values.release(object); Err(status) }
            }
        })?;
    }
    Ok(result.finish())
}

/// Formats one selected frame using the compact form emitted by php-src.
fn render_backtrace_frame(
    index: usize,
    frame: &EvalBacktraceFrame,
    options: i64,
    context: &ElephcEvalContext,
    values: &mut impl RuntimeValueOps,
) -> Result<String, EvalStatus> {
    let class = frame.class_name().unwrap_or_default();
    let call_type = frame.call_type().unwrap_or_default();
    let location = match frame.file() {
        "" => "[internal function]".to_string(),
        file => format!("{file}({})", frame.line()),
    };
    let mut rendered = format!("#{index} {location}: {class}{call_type}{}(", frame.function());
    if options & DEBUG_BACKTRACE_IGNORE_ARGS == 0 {
        append_rendered_arguments(&mut rendered, frame.arguments(), context, values)?;
    }
    rendered.push_str(")\n");
    Ok(rendered)
}

/// Appends the current values of all arguments in one active frame.
fn append_rendered_arguments(
    rendered: &mut String,
    frame: &EvalFunctionArgsFrame,
    context: &ElephcEvalContext,
    values: &mut impl RuntimeValueOps,
) -> Result<(), EvalStatus> {
    let Some(scope) = frame.scope() else {
        return Ok(());
    };
    for position in 0..frame.actual_count() {
        if position > 0 {
            rendered.push_str(", ");
        }
        if frame.is_sensitive(position) {
            rendered.push_str("Object(SensitiveParameterValue)");
            continue;
        }
        let value = eval_current_function_arg(position, frame, scope, values)?;
        rendered.push_str(&render_backtrace_argument(value, context, values)?);
        values.release(value)?;
    }
    Ok(())
}

/// Formats one argument using the compact scalar and container spellings used by backtraces.
fn render_backtrace_argument(
    value: RuntimeCellHandle,
    context: &ElephcEvalContext,
    values: &mut impl RuntimeValueOps,
) -> Result<String, EvalStatus> {
    match values.type_tag(value)? {
        EVAL_TAG_INT => Ok((values.raw_value_word(value)? as i64).to_string()),
        EVAL_TAG_FLOAT => Ok(f64::from_bits(values.raw_value_word(value)?).to_string()),
        EVAL_TAG_STRING => {
            let bytes = values.string_bytes(value)?;
            let value = escape_backtrace_string(&bytes);
            Ok(format!("'{value}'"))
        }
        EVAL_TAG_BOOL => Ok(if values.raw_value_word(value)? == 0 {
            "false".to_string()
        } else {
            "true".to_string()
        }),
        EVAL_TAG_ARRAY | EVAL_TAG_ASSOC => Ok("Array".to_string()),
        EVAL_TAG_OBJECT => {
            let identity = values.object_identity(value)?;
            let class_name = match context.dynamic_object_class_name(identity) {
                Some(class_name) => class_name,
                None => {
                    let class_name = values.object_class_name(value)?;
                    let bytes = values.string_bytes(class_name)?;
                    values.release(class_name)?;
                    String::from_utf8_lossy(&bytes).into_owned()
                }
            };
            Ok(format!("Object({class_name})"))
        }
        EVAL_TAG_RESOURCE => {
            let id = eval_int_value(value, values)?;
            Ok(format!("Resource id #{id}"))
        }
        EVAL_TAG_NULL => Ok("NULL".to_string()),
        EVAL_TAG_CALLABLE => Ok("Object(Closure)".to_string()),
        _ => Ok("Unknown".to_string()),
    }
}

/// Escapes string bytes with php-src's compact printable-ASCII backtrace notation.
fn escape_backtrace_string(bytes: &[u8]) -> String {
    const HEX: &[u8; 16] = b"0123456789ABCDEF";
    let mut escaped = String::with_capacity(bytes.len());
    for byte in bytes.iter().copied() {
        match byte {
            b'\\' => escaped.push_str("\\\\"),
            b'\n' => escaped.push_str("\\n"),
            b'\t' => escaped.push_str("\\t"),
            b'\r' => escaped.push_str("\\r"),
            0x0b => escaped.push_str("\\v"),
            0x0c => escaped.push_str("\\f"),
            0x1b => escaped.push_str("\\e"),
            0x20..=0x7e => escaped.push(char::from(byte)),
            _ => {
                escaped.push_str("\\x");
                escaped.push(char::from(HEX[usize::from(byte >> 4)]));
                escaped.push(char::from(HEX[usize::from(byte & 0x0f)]));
            }
        }
    }
    escaped
}

/// Reads an optional integer argument, applying the PHP default when absent.
fn optional_int_arg(
    value: Option<RuntimeCellHandle>,
    default: i64,
    values: &mut impl RuntimeValueOps,
) -> Result<i64, EvalStatus> {
    value.map_or(Ok(default), |value| eval_int_value(value, values))
}
