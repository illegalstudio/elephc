//! Purpose:
//! The scalar values an INI entry can carry, and the events the parser emits.
//!
//! Called from:
//! - `crate::scanner`, `crate::parser` and `crate::session`.
//!
//! Key details:
//! - Normal and raw scanner modes produce only strings; typed mode adds integers, floats,
//!   booleans and null, exactly the zval types `parse_ini_*` stores.

/// One INI value, the zval php would have stored.
#[derive(Debug, Clone, PartialEq)]
pub enum Value {
    /// A byte string.
    Str(Vec<u8>),
    /// An integer (typed mode numbers and `|` `&` `^` `~` `!` results).
    Int(i64),
    /// A float (typed mode decimals).
    Float(f64),
    /// A boolean (typed mode `true`/`on`/`yes` and `false`/`off`/`no`/`none`).
    Bool(bool),
    /// `null` (typed mode).
    Null,
}

/// The key of an `a[offset] = value` entry, after php's numeric-offset rule.
#[derive(Debug, Clone, PartialEq)]
pub enum OffsetKey {
    /// A decimal integer offset php stores as an integer key.
    Int(i64),
    /// Any other name.
    Str(Vec<u8>),
}

/// One callback of the php parser, in source order.
#[derive(Debug, Clone, PartialEq)]
pub enum Event {
    /// `[section]` (`ZEND_INI_PARSER_SECTION`).
    Section(Vec<u8>),
    /// `name = value` (`ZEND_INI_PARSER_ENTRY` with a value; bare names produce nothing).
    Entry { key: Vec<u8>, value: Value },
    /// `name[sub] = value` (`ZEND_INI_PARSER_POP_ENTRY`); `sub` is `None` for `name[] = value`.
    Offset { key: OffsetKey, sub: Option<Vec<u8>>, value: Value },
}
