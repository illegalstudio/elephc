//! Purpose:
//! Answers `Throwable::getTrace()` in interpreted code from the trace recorded on the object.
//!
//! Called from:
//! - Method dispatch, for `getTrace()` on any Throwable receiver.
//!
//! Key details:
//! - The recorded trace is the text of `getTraceAsString()`, so both accessors always agree.
//! - Frames carry `file`, `line`, `function`, `class` and `type`, without `args`: PHP's shape
//!   under `zend.exception_ignore_args`, the setting of its production configuration.

use super::super::super::*;
use super::super::collection_builder::EvalArrayBuilder;

/// One frame read back from a rendered trace line.
#[derive(Debug, PartialEq, Eq)]
struct TraceFrame<'a> {
    location: Option<(&'a str, i64)>,
    function: &'a str,
    class: Option<(&'a str, &'a str)>,
}

/// Builds the `getTrace()` array for a Throwable.
pub(in crate::interpreter) fn eval_throwable_trace_array(
    object: RuntimeCellHandle,
    context: &mut ElephcEvalContext,
    values: &mut impl RuntimeValueOps,
) -> Result<RuntimeCellHandle, EvalStatus> {
    let rendered = eval_method_call_result(object, "getTraceAsString", Vec::new(), context, values)?;
    let text = values.string_bytes(rendered);
    eval_release_value(context, values, rendered)?;
    let text = String::from_utf8_lossy(&text?).into_owned();
    let frames = parse_trace(&text);
    let mut result = EvalArrayBuilder::indexed(values, frames.len())?;
    for (position, frame) in frames.iter().enumerate() {
        result.index(position, |values| build_frame(frame, values))?;
    }
    Ok(result.finish())
}

/// Materializes one frame with PHP's key order.
fn build_frame<V: RuntimeValueOps>(
    frame: &TraceFrame<'_>,
    values: &mut V,
) -> Result<RuntimeCellHandle, EvalStatus> {
    let mut entry = EvalArrayBuilder::assoc(values, 5)?;
    if let Some((file, line)) = frame.location {
        entry.string("file", |values| values.string(file))?;
        entry.string("line", |values| values.int(line))?;
    }
    entry.string("function", |values| values.string(frame.function))?;
    if let Some((class, call_type)) = frame.class {
        entry.string("class", |values| values.string(class))?;
        entry.string("type", |values| values.string(call_type))?;
    }
    Ok(entry.finish())
}

/// Reads the numbered lines of a rendered trace; `{main}` and argument continuations are skipped.
fn parse_trace(text: &str) -> Vec<TraceFrame<'_>> {
    let mut frames = Vec::new();
    for line in text.lines() {
        // Only the next number starts a frame: a string argument may span lines.
        let Some(body) = line.strip_prefix(&format!("#{} ", frames.len())) else {
            continue;
        };
        if let Some(frame) = parse_frame(body) {
            frames.push(frame);
        }
    }
    frames
}

/// Splits one line into its location and call.
fn parse_frame(body: &str) -> Option<TraceFrame<'_>> {
    let (location, call) = match body.strip_prefix("[internal function]: ") {
        Some(call) => (None, call),
        None => {
            let (location, call) = body.split_once("): ")?;
            let (file, line) = location.rsplit_once('(')?;
            (Some((file, line.parse().ok()?)), call)
        }
    };
    let name = &call[..arguments_start(call)?];
    // A closure name may itself contain `::` or `->`, so only the text before it is split.
    let head = &name[..name.find('{').unwrap_or(name.len())];
    let separator = head.rfind("->").map(|at| (at, "->")).or_else(|| head.rfind("::").map(|at| (at, "::")));
    let (class, function) = match separator {
        Some((at, call_type)) => (Some((&name[..at], call_type)), &name[at + call_type.len()..]),
        None => (None, name),
    };
    Some(TraceFrame { location, function, class })
}

/// Returns where the argument list opens, past the braces of a closure name.
fn arguments_start(call: &str) -> Option<usize> {
    let mut depth = 0usize;
    for (at, byte) in call.bytes().enumerate() {
        match byte {
            b'{' => depth += 1,
            b'}' => depth = depth.saturating_sub(1),
            b'(' if depth == 0 => return Some(at),
            _ => {}
        }
    }
    None
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Every line shape a rendered trace holds reads back as PHP's frame.
    #[test]
    fn trace_lines_read_back_as_frames() {
        let text = "#0 /a.php(7) : eval()'d code(2): A::s('x): y')\n\
                    #1 [internal function]: {closure:A::b():3}(1)\n\
                    #2 /a.php(9): N\\B->i(Object(C))\n\
                    #3 {main}";
        let frames = parse_trace(text);
        assert_eq!(frames, vec![
            TraceFrame {
                location: Some(("/a.php(7) : eval()'d code", 2)),
                function: "s",
                class: Some(("A", "::")),
            },
            TraceFrame { location: None, function: "{closure:A::b():3}", class: None },
            TraceFrame { location: Some(("/a.php", 9)), function: "i", class: Some(("N\\B", "->")) },
        ]);
    }
}
