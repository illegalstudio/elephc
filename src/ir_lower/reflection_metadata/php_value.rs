//! Purpose:
//! A compile-time PHP value tree and its `serialize()` spelling, used to embed reflection
//! records as one static string.
//!
//! Called from:
//! - `crate::ir_lower::reflection_metadata` record builders.
//!
//! Key details:
//! - String lengths count the bytes the program sees, after compiler string escapes decode.
//! - Records only hold scalars and nested arrays; runtime values live in evaluator functions.

use elephc_builtin_contract::string_literal::{literal_bytes, push_literal_char};

/// One serializable value of a reflection record.
#[derive(Clone, Debug, PartialEq)]
pub(super) enum Value {
    Null,
    Bool(bool),
    Int(i64),
    Str(String),
    List(Vec<Value>),
    Map(Vec<(String, Value)>),
}

impl Value {
    /// Wraps text as a PHP string.
    pub(super) fn str(value: impl Into<String>) -> Self {
        Value::Str(value.into())
    }

    /// Wraps a name as the source spells it, whose private-use characters are not byte escapes.
    pub(super) fn name(value: &str) -> Self {
        Value::Str(literal_name(value))
    }

    /// Wraps optional text, storing `null` when absent.
    pub(super) fn opt_str(value: Option<String>) -> Self {
        value.map_or(Value::Null, Value::Str)
    }

    /// Appends this value's `serialize()` form to `out`.
    ///
    /// Strings keep the compiler's internal escaping, so the caller must hand the result to a
    /// string literal rather than to raw bytes.
    pub(super) fn write(&self, out: &mut String) {
        match self {
            Value::Null => out.push_str("N;"),
            Value::Bool(value) => out.push_str(if *value { "b:1;" } else { "b:0;" }),
            Value::Int(value) => {
                out.push_str("i:");
                out.push_str(&value.to_string());
                out.push(';');
            }
            Value::Str(value) => write_str(value, out),
            Value::List(items) => {
                out.push_str(&format!("a:{}:{{", items.len()));
                for (index, item) in items.iter().enumerate() {
                    out.push_str(&format!("i:{index};"));
                    item.write(out);
                }
                out.push('}');
            }
            Value::Map(entries) => {
                out.push_str(&format!("a:{}:{{", entries.len()));
                for (key, item) in entries {
                    write_key(key, out);
                    item.write(out);
                }
                out.push('}');
            }
        }
    }
}

/// Writes an array key, using PHP's integer form for a canonical decimal string.
fn write_key(key: &str, out: &mut String) {
    match key.parse::<i64>() {
        Ok(number) if number.to_string() == key => out.push_str(&format!("i:{number};")),
        _ => write_str(&literal_name(key), out),
    }
}

/// Encodes a source name as a string literal of the same bytes.
pub(super) fn literal_name(name: &str) -> String {
    let mut out = String::with_capacity(name.len());
    name.chars().for_each(|ch| push_literal_char(ch, &mut out));
    out
}

/// Returns how many bytes the program sees in a string literal's text.
pub(super) fn byte_len(text: &str) -> usize {
    literal_bytes(text).len()
}

/// Writes one length-prefixed string.
fn write_str(value: &str, out: &mut String) {
    out.push_str(&format!("s:{}:\"", byte_len(value)));
    out.push_str(value);
    out.push_str("\";");
}

/// Collects record fields, dropping the ones that hold their default.
#[derive(Default)]
pub(super) struct Record(Vec<(String, Value)>);

impl Record {
    /// Stores `value` under `key`, unless it is null, false, or an empty array.
    pub(super) fn set(&mut self, key: &str, value: Value) {
        let empty = match &value {
            Value::Null | Value::Bool(false) => true,
            Value::List(items) => items.is_empty(),
            Value::Map(entries) => entries.is_empty(),
            _ => false,
        };
        if !empty {
            self.0.push((key.to_string(), value));
        }
    }

    /// Drops the values stored under `keys`.
    pub(super) fn remove(&mut self, keys: &[&str]) {
        self.0.retain(|(key, _)| !keys.contains(&key.as_str()));
    }

    /// Returns the finished record.
    pub(super) fn finish(self) -> Value {
        Value::Map(self.0)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Verifies nested records serialize the way PHP's `unserialize()` reads them.
    #[test]
    fn records_serialize_like_php() {
        let mut record = Record::default();
        record.set("n", Value::str("é"));
        record.set("skipped", Value::Bool(false));
        record.set("l", Value::List(vec![Value::Int(3), Value::Null]));
        let mut out = String::new();
        record.finish().write(&mut out);
        assert_eq!(out, "a:2:{s:1:\"n\";s:2:\"é\";s:1:\"l\";a:2:{i:0;i:3;i:1;N;}}");
    }

    /// Verifies decimal string keys become integer keys, as PHP arrays require.
    #[test]
    fn numeric_keys_become_integers() {
        let mut out = String::new();
        Value::Map(vec![("7".into(), Value::Bool(true)), ("07".into(), Value::Null)]).write(&mut out);
        assert_eq!(out, "a:2:{i:7;b:1;s:2:\"07\";N;}");
    }
}
