//! Purpose:
//! Carries the `class_alias` names of a compile from the autoload pass that settles them to the
//! code generator, which gives each a row in the run-time class-name table.
//!
//! Called from:
//! - `crate::autoload::alias::settle_class_aliases` records the table.
//! - `crate::codegen_support::runtime::data::user` reads it when emitting `_classes_by_name`.
//!
//! Key details:
//! - An alias is the same class as its original, so it has no class declaration of its own; a
//!   name only a run-time string spells (`new $name`, `class_exists($name)`, `is_a($o, $name)`)
//!   reaches the original through its table row.
//! - Compile-scoped on the compiling thread, like `crate::eager_globals`: `stacker` grows the
//!   stack in place, so the thread that settles the aliases is the one that emits the data.

use std::cell::RefCell;

thread_local! {
    /// `(alias, original)` pairs as spelled by the program, in a stable order.
    static CLASS_ALIASES: RefCell<Vec<(String, String)>> = const { RefCell::new(Vec::new()) };
}

/// Replaces the recorded aliases; an empty list forgets a previous compile's.
pub(crate) fn set(mut aliases: Vec<(String, String)>) {
    aliases.sort();
    CLASS_ALIASES.with(|cell| *cell.borrow_mut() = aliases);
}

/// Whether `name` (any case, with or without a leading backslash) is a recorded alias.
pub(crate) fn contains(name: &str) -> bool {
    let name = name.trim_start_matches('\\');
    CLASS_ALIASES.with(|cell| {
        cell.borrow().iter().any(|(alias, _)| alias.trim_start_matches('\\').eq_ignore_ascii_case(name))
    })
}

/// The recorded `(alias, original)` pairs.
pub(crate) fn all() -> Vec<(String, String)> {
    CLASS_ALIASES.with(|cell| cell.borrow().clone())
}
