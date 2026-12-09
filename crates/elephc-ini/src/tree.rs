//! Purpose:
//! The result array php's INI callbacks build, as a plain tree a host can materialize once.
//!
//! Called from:
//! - Magician's eval `parse_ini_file()` and `parse_ini_string()`.
//!
//! Key details:
//! - Replays the events exactly as `php_simple_ini_parser_cb` and `php_ini_parser_cb_with_sections`
//!   (ext/standard/basic_functions.c) do: a repeated key replaces its value in place, `x[] = v`
//!   appends at the next free integer key, `x[k] = v` writes `k` and a non-array `x` is reset to
//!   an array first.
//! - Keys follow php's symbol-table rule: a canonical decimal integer string is an integer key.

use crate::value::{Event, OffsetKey, Value};

/// An array key.
#[derive(Debug, Clone, PartialEq)]
pub enum Key {
    /// An integer key.
    Int(i64),
    /// A string key that is not a canonical decimal integer.
    Str(Vec<u8>),
}

/// One node of the result.
#[derive(Debug, Clone, PartialEq)]
pub enum Node {
    /// A scalar the INI parser stored.
    Value(Value),
    /// An array in insertion order.
    Array(Vec<(Key, Node)>),
}

/// php's `ZEND_HANDLE_NUMERIC_STR`: a canonical decimal integer string is an integer key.
pub fn symtable_key(bytes: &[u8]) -> Key {
    let digits = bytes.strip_prefix(b"-").unwrap_or(bytes);
    let canonical = !digits.is_empty()
        && digits.iter().all(u8::is_ascii_digit)
        && (digits[0] != b'0' || bytes == b"0")
        && digits.len() <= 20;
    if canonical {
        if let Ok(text) = std::str::from_utf8(bytes) {
            if let Ok(number) = text.parse::<i64>() {
                return Key::Int(number);
            }
        }
    }
    Key::Str(bytes.to_vec())
}

/// Sets `key` in an array node, keeping the slot's position when it already exists.
fn set(entries: &mut Vec<(Key, Node)>, key: Key, node: Node) {
    match entries.iter_mut().find(|(existing, _)| *existing == key) {
        Some(slot) => slot.1 = node,
        None => entries.push((key, node)),
    }
}

/// The key `$array[] = ...` would take.
fn next_index(entries: &[(Key, Node)]) -> i64 {
    entries
        .iter()
        .filter_map(|(key, _)| match key {
            Key::Int(number) => Some(*number),
            Key::Str(_) => None,
        })
        .max()
        .map_or(0, |highest| highest.saturating_add(1))
}

/// Applies one `x[...] = value` event to the array `entries`.
fn offset(entries: &mut Vec<(Key, Node)>, key: Key, sub: Option<&[u8]>, value: Value) {
    let position = match entries.iter().position(|(existing, _)| *existing == key) {
        Some(position) => position,
        None => {
            entries.push((key, Node::Array(Vec::new())));
            entries.len() - 1
        }
    };
    if !matches!(entries[position].1, Node::Array(_)) {
        entries[position].1 = Node::Array(Vec::new());
    }
    let Node::Array(list) = &mut entries[position].1 else {
        return;
    };
    match sub {
        None => {
            let index = next_index(list);
            list.push((Key::Int(index), Node::Value(value)));
        }
        Some(sub) => set(list, symtable_key(sub), Node::Value(value)),
    }
}

/// Replays `events` into the array `parse_ini_*` returns.
pub fn build(events: &[Event], process_sections: bool) -> Vec<(Key, Node)> {
    let mut result: Vec<(Key, Node)> = Vec::new();
    let mut active: Option<Key> = None;
    for event in events {
        if let Event::Section(name) = event {
            if process_sections {
                let key = symtable_key(name);
                set(&mut result, key.clone(), Node::Array(Vec::new()));
                active = Some(key);
            }
            continue;
        }
        let target = match &active {
            Some(key) => match result.iter_mut().find(|(existing, _)| existing == key) {
                Some((_, Node::Array(section))) => section,
                _ => continue,
            },
            None => &mut result,
        };
        match event {
            Event::Entry { key, value } => {
                set(target, symtable_key(key), Node::Value(value.clone()));
            }
            Event::Offset { key, sub, value } => {
                let key = match key {
                    OffsetKey::Int(number) => Key::Int(*number),
                    OffsetKey::Str(text) => Key::Str(text.clone()),
                };
                offset(target, key, sub.as_deref(), value.clone());
            }
            Event::Section(_) => {}
        }
    }
    result
}
