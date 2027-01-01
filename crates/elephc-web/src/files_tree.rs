//! Purpose:
//! Builds php's `$_FILES` array for a multipart request without going through the `parse_str`
//! engine, and renders it as JSON for the prelude to `json_decode`.
//!
//! Called from:
//! - `crate::uploads::process`, which registers every accepted file part.
//!
//! Key details:
//! - php registers the attributes it generates for an upload (`name`, `type`, ...) without
//!   counting them against `max_input_vars`, but the `parse_str` engine counts every pair, so
//!   the registration is replayed here: name mangling, bracket parsing and the
//!   `max_input_nesting_level` bound follow `php_register_variable_ex` exactly as the engine's
//!   own plan does (`elephc-mbstring` `input::names::registration`, which this mirrors).
//! - Arrays behave like php arrays: canonical integer keys are integers, `[]` appends at the
//!   next free index, a scalar in the way of a nested key is replaced by an array, and a nesting
//!   overflow removes the root again.
//! - JSON object keys are decoded by `json_decode(..., true)` into the same integer-or-string
//!   keys, and the integer leaves (`error`, `size`) stay integers.

use std::collections::HashMap;

/// A php array key: canonical decimal integers are integers, everything else a string.
#[derive(Clone, Debug, PartialEq, Eq, Hash)]
pub(crate) enum Key {
    /// An integer key.
    Int(i64),
    /// A string key.
    Str(String),
}

/// One value of the tree: a string or integer leaf, or a nested array.
#[derive(Debug)]
pub(crate) enum Value {
    /// A string leaf (`name`, `type`, `tmp_name`, ...).
    Str(String),
    /// An integer leaf (`error`, `size`).
    Int(i64),
    /// A nested array.
    Table(Table),
}

/// An ordered php array with its next free integer index.
#[derive(Debug, Default)]
pub(crate) struct Table {
    /// Entries in insertion order; removed entries leave `None` so positions stay stable.
    items: Vec<Option<(Key, Value)>>,
    /// Key to position in `items`.
    index: HashMap<Key, usize>,
    /// php's next free integer index, `None` until an integer key exists.
    next: Option<i64>,
}

/// One ordered mutation of the registration plan, relative to the table entered so far.
#[derive(Debug)]
enum Step {
    /// Resolve or create an array child; `None` appends.
    Enter(Option<Key>),
    /// Write the value; `None` appends.
    Store(Option<Key>),
    /// Remove this key from the root after a nesting overflow.
    RemoveRoot(Key),
}

impl Table {
    /// Returns the position of `key`, inserting `fill` when the key is new; `None` appends.
    fn position(&mut self, key: Option<&Key>, fill: Value) -> usize {
        let key = match key {
            Some(key) => key.clone(),
            None => Key::Int(self.next.unwrap_or(0)),
        };
        if let Some(&at) = self.index.get(&key) {
            return at;
        }
        if let Key::Int(number) = key {
            self.next = Some(self.next.map_or(number.saturating_add(1), |next| next.max(number.saturating_add(1))));
        }
        self.items.push(Some((key.clone(), fill)));
        self.index.insert(key, self.items.len() - 1);
        self.items.len() - 1
    }

    /// Removes `key` if present.
    fn remove(&mut self, key: &Key) {
        if let Some(at) = self.index.remove(key) {
            self.items[at] = None;
        }
    }

    /// Applies `steps` to this table, storing `value` at the end.
    fn apply(&mut self, steps: &[Step], value: Value) {
        match steps.split_first() {
            None => {}
            Some((Step::Enter(key), rest)) => {
                let at = self.position(key.as_ref(), Value::Table(Table::default()));
                if let Some((_, slot)) = self.items[at].as_mut() {
                    if !matches!(slot, Value::Table(_)) {
                        *slot = Value::Table(Table::default());
                    }
                    if let Value::Table(child) = slot {
                        child.apply(rest, value);
                    }
                }
            }
            Some((Step::Store(key), _)) => {
                let at = self.position(key.as_ref(), Value::Int(0));
                if let Some((_, slot)) = self.items[at].as_mut() {
                    *slot = value;
                }
            }
            Some((Step::RemoveRoot(key), _)) => self.remove(key),
        }
    }

    /// Registers `value` under the php variable `name`, as `$_FILES[...]` registration does.
    pub(crate) fn register(&mut self, name: &str, max_nesting: i64, value: Value) {
        let steps = registration(name.as_bytes(), max_nesting);
        // A nesting overflow keeps the parents it already created and then drops the root,
        // which lives in this (the outermost) table, not in the child the steps entered.
        match steps.split_last() {
            Some((Step::RemoveRoot(key), entered)) => {
                self.apply(entered, value);
                self.remove(key);
            }
            _ => self.apply(&steps, value),
        }
    }

    /// Returns whether the table holds no entry.
    pub(crate) fn is_empty(&self) -> bool {
        self.index.is_empty()
    }

    /// Returns the `depth` a `json_decode` needs to read [`Table::to_json`] back whole. php
    /// counts the scalars of the innermost object as one more level, so a flat table is 2.
    pub(crate) fn depth(&self) -> i64 {
        self.object_depth() + 1
    }

    /// Returns how many objects the deepest chain of nested tables holds (a flat table is 1).
    fn object_depth(&self) -> i64 {
        let deepest = self
            .items
            .iter()
            .flatten()
            .filter_map(|(_, value)| match value {
                Value::Table(table) => Some(table.object_depth()),
                _ => None,
            })
            .max()
            .unwrap_or(0);
        deepest + 1
    }

    /// Renders the table as a JSON object whose keys `json_decode(…, true)` turns back into
    /// php keys (a table is always an object; numeric keys decode to integers).
    pub(crate) fn to_json(&self) -> String {
        let mut out = String::new();
        self.write_json(&mut out);
        out
    }

    /// Appends this table's JSON object to `out`.
    fn write_json(&self, out: &mut String) {
        out.push('{');
        let mut first = true;
        for (key, value) in self.items.iter().flatten() {
            if !first {
                out.push(',');
            }
            first = false;
            match key {
                Key::Int(number) => json_string(&number.to_string(), out),
                Key::Str(text) => json_string(text, out),
            }
            out.push(':');
            match value {
                Value::Str(text) => json_string(text, out),
                Value::Int(number) => out.push_str(&number.to_string()),
                Value::Table(table) => table.write_json(out),
            }
        }
        out.push('}');
    }
}

/// Appends `text` as a JSON string literal.
fn json_string(text: &str, out: &mut String) {
    out.push('"');
    for ch in text.chars() {
        match ch {
            '"' => out.push_str("\\\""),
            '\\' => out.push_str("\\\\"),
            c if u32::from(c) < 0x20 => out.push_str(&format!("\\u{:04x}", u32::from(c))),
            c => out.push(c),
        }
    }
    out.push('"');
}

/// Normalizes a name part: only canonical signed decimal 64-bit integers become integer keys.
fn key_of(text: &str) -> Key {
    match text.parse::<i64>() {
        Ok(number) if number.to_string() == text => Key::Int(number),
        _ => Key::Str(text.to_string()),
    }
}

/// php's cookie-prefix guard: mangling must not conjure `__Host-` / `__Secure-` names.
fn forbidden(name: &str, original: &str) -> bool {
    ["__Host-", "__Secure-"].iter().any(|prefix| name.starts_with(prefix) && !original.starts_with(prefix))
}

/// Pushes an enter/store step unless the name is forbidden; `false` stops the plan.
fn push(steps: &mut Vec<Step>, name: Option<&str>, original: &str, enter: bool) -> bool {
    if name.is_some_and(|name| forbidden(name, original)) {
        return false;
    }
    let key = name.map(key_of);
    steps.push(if enter { Step::Enter(key) } else { Step::Store(key) });
    true
}

/// Plans the registration of one variable name, mirroring `php_register_variable_ex`.
fn registration(name: &[u8], max_nesting: i64) -> Vec<Step> {
    let original_bytes = cut_nul(name);
    let leading = original_bytes.iter().take_while(|&&byte| byte == b' ').count();
    let original = String::from_utf8_lossy(&original_bytes[leading..]).into_owned();
    let mut bytes = original.as_bytes().to_vec();
    let bracket = bytes.iter().position(|&byte| byte == b'[');
    let root_end = bracket.unwrap_or(bytes.len());
    for byte in &mut bytes[..root_end] {
        if matches!(*byte, b' ' | b'.') {
            *byte = b'_';
        }
    }
    let mut steps = Vec::new();
    if root_end == 0 {
        return steps;
    }
    let text = |from: usize, bytes: &[u8]| -> String {
        String::from_utf8_lossy(cut_nul(&bytes[from..])).into_owned()
    };
    let root = key_of(&text(0, &bytes[..root_end]));
    let Some(mut cursor) = bracket else {
        push(&mut steps, Some(&text(0, &bytes)), &original, false);
        return steps;
    };
    bytes[cursor] = 0;
    let (mut index, mut depth) = (Some(0usize), 0i64);
    loop {
        depth += 1;
        if depth > max_nesting {
            steps.push(Step::RemoveRoot(root));
            return steps;
        }
        let start = cursor + 1;
        let probe = start + usize::from(bytes.get(start).is_some_and(|byte| matches!(byte, b' ' | b'\t'..=b'\r')));
        let close = bytes[probe.min(bytes.len())..].iter().position(|&byte| byte == b']').map(|offset| probe + offset);
        let Some(close) = close else {
            bytes[start - 1] = b'_';
            for byte in &mut bytes[start..] {
                if matches!(*byte, b' ' | b'.' | b'[') {
                    *byte = b'_';
                }
            }
            push(&mut steps, index.map(|from| text(from, &bytes)).as_deref(), &original, false);
            return steps;
        };
        let next_index = (close != probe).then_some(start);
        bytes[close] = 0;
        let current = index.map(|from| text(from, &bytes));
        if !push(&mut steps, current.as_deref(), &original, true) {
            return steps;
        }
        index = next_index;
        cursor = close + 1;
        if bytes.get(cursor) != Some(&b'[') {
            push(&mut steps, index.map(|from| text(from, &bytes)).as_deref(), &original, false);
            return steps;
        }
        bytes[cursor] = 0;
    }
}

/// Returns the bytes before the first NUL, as php's C strings do.
fn cut_nul(bytes: &[u8]) -> &[u8] {
    bytes.split(|&byte| byte == 0).next().unwrap_or(&[])
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Registers `names` with a string leaf each and returns the rendered JSON.
    fn build(names: &[&str], nesting: i64) -> String {
        let mut table = Table::default();
        for (n, name) in names.iter().enumerate() {
            table.register(name, nesting, Value::Str(format!("v{n}")));
        }
        table.to_json()
    }

    /// A plain name is one key; mangling turns spaces and dots of the base into underscores.
    #[test]
    fn plain_and_mangled_names() {
        assert_eq!(build(&["a", " b.c d"], 64), r#"{"a":"v0","b_c_d":"v1"}"#);
    }

    /// Nested keys build nested tables; `[]` appends at the next free index; integer keys
    /// move the append counter.
    #[test]
    fn nested_and_append_keys() {
        assert_eq!(build(&["f[]", "f[]", "f[5]", "f[]"], 64), r#"{"f":{"0":"v0","1":"v1","5":"v2","6":"v3"}}"#);
        assert_eq!(build(&["h[a][b]", "h[a][c]"], 64), r#"{"h":{"a":{"b":"v0","c":"v1"}}}"#);
    }

    /// A scalar in the way of a nested key is replaced by an array, and a later scalar write
    /// replaces the array, as php does.
    #[test]
    fn scalars_and_arrays_replace_each_other() {
        assert_eq!(build(&["f[a]", "f[a][b]"], 64), r#"{"f":{"a":{"b":"v1"}}}"#);
        assert_eq!(build(&["f[a][b]", "f[a]"], 64), r#"{"f":{"a":"v1"}}"#);
    }

    /// A name nested deeper than `max_input_nesting_level` is dropped entirely.
    #[test]
    fn nesting_overflow_removes_the_root() {
        assert_eq!(build(&["f[a][b]"], 1), "{}");
        assert_eq!(build(&["f[a][b]"], 2), r#"{"f":{"a":{"b":"v0"}}}"#);
    }

    /// Whitespace after the bracket is skipped once and an empty group appends.
    #[test]
    fn bracket_whitespace_and_empty_groups() {
        assert_eq!(build(&["z[ ]"], 64), r#"{"z":{"0":"v0"}}"#);
    }

    /// The depth counts the objects of the deepest chain, so a `json_decode` given exactly that
    /// depth reads the document whole.
    #[test]
    fn depth_counts_the_nested_objects() {
        let mut table = Table::default();
        table.register("f", 64, Value::Str("v".to_string()));
        assert_eq!(table.depth(), 2);
        table.register("g[a][b]", 64, Value::Str("v".to_string()));
        assert_eq!(table.depth(), 4);
    }

    /// Strings are escaped and integer leaves stay integers.
    #[test]
    fn json_escapes_text_and_keeps_integers() {
        let mut table = Table::default();
        table.register("f", 64, Value::Str("a\"b\\c\n".to_string()));
        table.register("g", 64, Value::Int(-4));
        assert_eq!(table.to_json(), "{\"f\":\"a\\\"b\\\\c\\u000a\",\"g\":-4}");
    }
}
