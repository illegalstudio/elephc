//! Purpose:
//! Builds php's `$_FILES` array for a multipart request without going through the `parse_str`
//! engine, and renders it for the prelude to `unserialize()`. `request_parse_body()` uses the
//! same tables for both of its arrays.
//!
//! Called from:
//! - `crate::uploads::process`, which registers every accepted file part.
//! - `crate::parse_body`, for the form fields of `request_parse_body()`.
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
//! - Names and values are bytes, and the serialized form keeps them all. The JSON rendering,
//!   which replaces what is not UTF-8, only serves the tests.

use elephc_memory_contract::Charge;
use std::collections::HashMap;

/// A php array key: canonical decimal integers are integers, everything else a string.
#[derive(Clone, Debug, PartialEq, Eq, Hash)]
pub(crate) enum Key {
    /// An integer key.
    Int(i64),
    /// A string key.
    Str(Vec<u8>),
}

/// One value of the tree: a string or integer leaf, or a nested array.
#[derive(Debug)]
pub(crate) enum Value {
    /// A string leaf (`name`, `type`, `tmp_name`, ...).
    Str(Vec<u8>),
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
    /// What the whole tree counts against `memory_limit`; only an outermost table holds one.
    /// It never shrinks: what a replaced value frees is taken up by later registrations.
    charge: Option<Charge>,
    /// What the whole tree retains now, kept by an outermost table only.
    live: usize,
}

/// What one slot of a table's entry list costs.
const ITEM: usize = std::mem::size_of::<Option<(Key, Value)>>();

/// What one bucket of a table's index costs: the key, its position and the control byte.
const BUCKET: usize = std::mem::size_of::<(Key, usize)>() + 1;

/// Returns the bytes the list and the index of a table holding `len` entries have allocated.
/// Both grow by doubling from four slots, and the index keeps an eighth of its buckets free.
fn storage(len: usize) -> usize {
    if len == 0 {
        return 0;
    }
    let slots = len.next_power_of_two().max(4);
    let buckets = (len + len / 7 + 1).next_power_of_two().max(4);
    slots * ITEM + buckets * BUCKET
}

impl Value {
    /// Returns the bytes this value holds outside its entry.
    fn size(&self) -> usize {
        match self {
            Value::Str(text) => text.len(),
            Value::Int(_) => 0,
            Value::Table(table) => table.size(),
        }
    }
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
    pub(crate) fn register(&mut self, name: &[u8], max_nesting: i64, value: Value) {
        let steps = registration(name, max_nesting);
        let Some(freed) = self.reserve(&steps, &value) else {
            return;
        };
        // A nesting overflow keeps the parents it already created and then drops the root,
        // which lives in this (the outermost) table, not in the child the steps entered.
        match steps.split_last() {
            Some((Step::RemoveRoot(key), entered)) => {
                self.apply(entered, value);
                self.remove(key);
            }
            _ => self.apply(&steps, value),
        }
        self.live = self.live.saturating_sub(freed);
    }

    /// Charges what applying `steps` allocates, before it is allocated, and returns what it then
    /// frees. Answers `None` when the host refused and returned.
    fn reserve(&mut self, steps: &[Step], value: &Value) -> Option<usize> {
        let (added, freed) = self.delta(steps, value);
        let live = self.live.saturating_add(added);
        let charged = self.charge.as_ref().map_or(0, Charge::bytes);
        if live > charged {
            match &mut self.charge {
                Some(charge) => {
                    if !charge.grow(live - charged) {
                        return None;
                    }
                }
                None => self.charge = Some(Charge::new(live)?),
            }
        }
        self.live = live;
        Some(freed)
    }

    /// Returns the bytes applying `steps` with `value` allocates and frees. A key that is already
    /// there costs nothing again, and a removed entry keeps its slot.
    fn delta(&self, steps: &[Step], value: &Value) -> (usize, usize) {
        let (mut added, mut freed) = (0usize, 0usize);
        let mut table = Some(self);
        // What the outermost table's own storage grows by, which a removed root does not free.
        let mut outer = 0usize;
        for (at, step) in steps.iter().enumerate() {
            let (key, enter) = match step {
                Step::Enter(key) => (key, true),
                Step::Store(key) => (key, false),
                Step::RemoveRoot(key) => {
                    // Frees the root as it was and whatever these steps just added under it.
                    let existing = self.value_of(Some(key)).map_or(0, Value::size);
                    let new_entries = if at == 0 { 0 } else { added.saturating_sub(outer) };
                    return (added, existing + new_entries);
                }
            };
            let existing = table.and_then(|table| table.value_of(key.as_ref()));
            if existing.is_none() {
                let key_text = match key {
                    Some(Key::Str(text)) => text.len(),
                    _ => 0,
                };
                let len = table.map_or(0, |table| table.items.len());
                let grown = storage(len + 1) - storage(len);
                if at == 0 {
                    outer = grown;
                }
                added = added.saturating_add(grown + 2 * key_text);
            }
            if enter {
                table = match existing {
                    Some(Value::Table(child)) => Some(child),
                    Some(scalar) => {
                        freed += scalar.size();
                        None
                    }
                    None => None,
                };
            } else {
                added = added.saturating_add(value.size());
                freed += existing.map_or(0, Value::size);
                break;
            }
        }
        (added, freed)
    }

    /// Returns the value stored under `key`; an append (`None`) names no existing one.
    fn value_of(&self, key: Option<&Key>) -> Option<&Value> {
        let at = *self.index.get(key?)?;
        self.items[at].as_ref().map(|(_, value)| value)
    }

    /// Returns the bytes this table's entries retain.
    fn size(&self) -> usize {
        storage(self.items.len()) + self.items.iter().map(|item| {
            item.as_ref().map_or(0, |(key, value)| {
                let key_text = match key {
                    Key::Str(text) => text.len(),
                    Key::Int(_) => 0,
                };
                2 * key_text + value.size()
            })
        }).sum::<usize>()
    }

    /// Returns how many bytes `serialize()` appends, without allocating them.
    pub(crate) fn serialized_len(&self) -> usize {
        let mut len = 4 + digits(self.index.len() as i64) + 1;
        for (key, value) in self.items.iter().flatten() {
            len += match key {
                Key::Int(number) => 3 + digits(*number),
                Key::Str(text) => string_len(text),
            };
            len += match value {
                Value::Str(text) => string_len(text),
                Value::Int(number) => 3 + digits(*number),
                Value::Table(table) => table.serialized_len(),
            };
        }
        len
    }

    /// Returns whether the table holds no entry.
    pub(crate) fn is_empty(&self) -> bool {
        self.index.is_empty()
    }

    /// Renders the table as a JSON object, for test assertions.
    #[cfg(test)]
    pub(crate) fn to_json(&self) -> String {
        let mut out = String::new();
        self.write_json(&mut out);
        out
    }

    /// Appends this table's JSON object to `out`.
    #[cfg(test)]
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
                Key::Str(text) => json_string(&String::from_utf8_lossy(text), out),
            }
            out.push(':');
            match value {
                Value::Str(text) => json_string(&String::from_utf8_lossy(text), out),
                Value::Int(number) => out.push_str(&number.to_string()),
                Value::Table(table) => table.write_json(out),
            }
        }
        out.push('}');
    }

    /// Appends this table in the format `unserialize()` reads.
    pub(crate) fn serialize(&self, out: &mut Vec<u8>) {
        out.extend_from_slice(format!("a:{}:{{", self.index.len()).as_bytes());
        for (key, value) in self.items.iter().flatten() {
            match key {
                Key::Int(number) => serialize_int(*number, out),
                Key::Str(text) => serialize_string(text, out),
            }
            match value {
                Value::Str(text) => serialize_string(text, out),
                Value::Int(number) => serialize_int(*number, out),
                Value::Table(table) => table.serialize(out),
            }
        }
        out.push(b'}');
    }
}

/// Returns the length of `number` in decimal, sign included.
fn digits(number: i64) -> usize {
    let sign = usize::from(number < 0);
    sign + number.unsigned_abs().checked_ilog10().unwrap_or(0) as usize + 1
}

/// Returns the length of one byte string in the format `unserialize()` reads.
fn string_len(text: &[u8]) -> usize {
    text.len() + digits(text.len() as i64) + 6
}

/// Appends one integer in the format `unserialize()` reads.
fn serialize_int(number: i64, out: &mut Vec<u8>) {
    out.extend_from_slice(format!("i:{number};").as_bytes());
}

/// Appends one byte string in the format `unserialize()` reads.
fn serialize_string(text: &[u8], out: &mut Vec<u8>) {
    out.extend_from_slice(format!("s:{}:\"", text.len()).as_bytes());
    out.extend_from_slice(text);
    out.extend_from_slice(b"\";");
}

/// Appends `text` as a JSON string literal.
#[cfg(test)]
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
fn key_of(text: &[u8]) -> Key {
    match std::str::from_utf8(text).map(str::parse::<i64>) {
        Ok(Ok(number)) if number.to_string().as_bytes() == text => Key::Int(number),
        _ => Key::Str(text.to_vec()),
    }
}

/// php's cookie-prefix guard: mangling must not conjure `__Host-` / `__Secure-` names.
fn forbidden(name: &[u8], original: &[u8]) -> bool {
    [&b"__Host-"[..], b"__Secure-"].iter().any(|prefix| name.starts_with(prefix) && !original.starts_with(prefix))
}

/// Pushes an enter/store step unless the name is forbidden; `false` stops the plan.
fn push(steps: &mut Vec<Step>, name: Option<&[u8]>, original: &[u8], enter: bool) -> bool {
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
    let original = &original_bytes[leading..];
    let mut bytes = original.to_vec();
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
    let text = |from: usize, bytes: &[u8]| cut_nul(&bytes[from..]).to_vec();
    let root = key_of(&text(0, &bytes[..root_end]));
    let Some(mut cursor) = bracket else {
        push(&mut steps, Some(&text(0, &bytes)), original, false);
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
            push(&mut steps, index.map(|from| text(from, &bytes)).as_deref(), original, false);
            return steps;
        };
        let next_index = (close != probe).then_some(start);
        bytes[close] = 0;
        let current = index.map(|from| text(from, &bytes));
        if !push(&mut steps, current.as_deref(), original, true) {
            return steps;
        }
        index = next_index;
        cursor = close + 1;
        if bytes.get(cursor) != Some(&b'[') {
            push(&mut steps, index.map(|from| text(from, &bytes)).as_deref(), original, false);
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
            table.register(name.as_bytes(), nesting, Value::Str(format!("v{n}").into_bytes()));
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

    /// The tree is charged against `memory_limit` as it grows, stops growing when the host
    /// refuses, and gives everything back when dropped.
    #[test]
    fn growth_is_charged_before_it_is_made() {
        use elephc_memory_contract::fake;
        fake::reset();
        let mut table = Table::default();
        table.register(b"a[b][c]", 64, Value::Str(b"v".to_vec()));
        let one = fake::live();
        assert!(one > 3 * std::mem::size_of::<Value>() as u64, "{one}");
        fake::set_limit(one);
        table.register(b"d", 64, Value::Str(b"v".to_vec()));
        assert_eq!((fake::live(), table.index.len()), (one, 1));
        drop(table);
        assert_eq!(fake::live(), 0);
        fake::reset();
    }

    /// The charge covers the spare capacity of every list and index, which deeply nested names
    /// with one entry each would otherwise hold for free.
    #[test]
    fn spare_capacity_is_charged() {
        use elephc_memory_contract::fake;
        /// Returns what the lists and indexes of `table` and its children have allocated.
        fn allocated(table: &Table) -> usize {
            let children: usize = table.items.iter().flatten().map(|(_, value)| match value {
                Value::Table(child) => allocated(child),
                _ => 0,
            }).sum();
            children + table.items.capacity() * ITEM
                + table.index.capacity() * std::mem::size_of::<(Key, usize)>()
        }
        fake::reset();
        let mut table = Table::default();
        for n in 0..200 {
            table.register(format!("a{n}[b][c][d][e]").as_bytes(), 64, Value::Int(1));
        }
        for n in 0..200 {
            table.register(format!("list[{n}]").as_bytes(), 64, Value::Int(1));
        }
        assert!(fake::live() >= allocated(&table) as u64, "{} {}", fake::live(), allocated(&table));
        drop(table);
        assert_eq!(fake::live(), 0);
        fake::reset();
    }

    /// A repeated name costs its storage once: what a replaced value or a removed root frees
    /// is taken up by the next registration instead of being charged again.
    #[test]
    fn repeated_names_are_charged_once() {
        use elephc_memory_contract::fake;
        fake::reset();
        let mut table = Table::default();
        let repeat = |table: &mut Table| {
            table.register(b"a[b][c][d]", 64, Value::Str(vec![b'v'; 100]));
            table.register(b"a[b]", 64, Value::Str(b"short".to_vec()));
            table.register(b"o[p][q][r]", 2, Value::Int(1));
        };
        for _ in 0..3 {
            repeat(&mut table);
        }
        let settled = fake::live();
        for _ in 0..1000 {
            repeat(&mut table);
        }
        // Only the slot each removed root leaves behind still costs.
        assert!(fake::live() - settled <= storage(1000 * 2) as u64, "{settled} {}", fake::live());
        let mut same = Table::default();
        // The second one holds the new value and the old one at once, the peak of a replacement.
        same.register(b"a[b][c]", 64, Value::Str(b"v".to_vec()));
        same.register(b"a[b][c]", 64, Value::Str(b"v".to_vec()));
        let once = fake::live();
        for _ in 0..1000 {
            same.register(b"a[b][c]", 64, Value::Str(b"v".to_vec()));
        }
        assert_eq!(fake::live(), once);
        drop((table, same));
        assert_eq!(fake::live(), 0);
        fake::reset();
    }

    /// The announced length is the length written.
    #[test]
    fn serialized_length_is_exact() {
        let mut table = Table::default();
        for name in [&b"a"[..], b"-12", b"b[]", b"b[long key][x]"] {
            table.register(name, 64, Value::Str(vec![b'v'; 123]));
        }
        table.register(b"n", 64, Value::Int(-4096));
        table.register(b"z", 64, Value::Int(0));
        let mut out = Vec::new();
        table.serialize(&mut out);
        assert_eq!(table.serialized_len(), out.len());
    }

    /// Strings are escaped and integer leaves stay integers.
    #[test]
    fn json_escapes_text_and_keeps_integers() {
        let mut table = Table::default();
        table.register(b"f", 64, Value::Str(b"a\"b\\c\n".to_vec()));
        table.register(b"g", 64, Value::Int(-4));
        assert_eq!(table.to_json(), "{\"f\":\"a\\\"b\\\\c\\u000a\",\"g\":-4}");
    }

    /// The serialized form keeps integer keys, integer leaves and bytes that are not UTF-8.
    #[test]
    fn serializes_for_unserialize() {
        let mut table = Table::default();
        table.register(b"f[]", 64, Value::Str(b"\xff\"".to_vec()));
        table.register(b"n\xfe", 64, Value::Int(-4));
        let mut out = Vec::new();
        table.serialize(&mut out);
        assert_eq!(out, b"a:2:{s:1:\"f\";a:1:{i:0;s:2:\"\xff\"\";}s:2:\"n\xfe\";i:-4;}");
    }
}
