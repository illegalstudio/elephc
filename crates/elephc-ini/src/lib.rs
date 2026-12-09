//! Purpose:
//! PHP's INI scanner and parser (`parse_ini_file()` and `parse_ini_string()`), ported from
//! php-src 8.5's `Zend/zend_ini_scanner.l` and `Zend/zend_ini_parser.y`.
//!
//! Called from:
//! - The compiled `parse_ini_*` prelude and Magician's eval builtins, through `abi`.
//!
//! Key details:
//! - The scanner is re2c's output for php's own rules; the parser is bison's LALR tables for
//!   php's grammar, so accepted input, typed values and syntax-error wording match php's.
//! - The crate owns the language only. Arrays, constants, files and warnings stay with the
//!   caller, which replays the typed `Event`s the parse produced.

mod abi;
mod numeric;
mod parser;
mod scanner;
mod session;
mod tables;
mod tree;
mod value;

#[cfg(test)]
mod tests;

#[cfg(test)]
mod tree_tests;

pub use scanner::{MODE_NORMAL, MODE_RAW, MODE_TYPED};
pub use session::{Failure, Session};
pub use tree::{build as build_tree, symtable_key, Key, Node};
pub use value::{Event, OffsetKey, Value};
