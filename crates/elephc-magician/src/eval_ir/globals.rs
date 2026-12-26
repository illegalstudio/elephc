//! Purpose:
//! Names the variables EvalIR uses for `$GLOBALS[...]` elements.
//!
//! Called from:
//! - `crate::lower::globals` when it lowers a `$GLOBALS` element.
//! - `crate::scope` and the interpreter when they resolve such a variable.
//!
//! Key details:
//! - `$GLOBALS['x']` is the global `$x` itself, so it is an ordinary variable operation on a name
//!   that always resolves through the global scope, from every activation.
//! - PHP source cannot spell a variable name that contains NUL, so these never collide with one.

/// Prefix of the variable name that stands for one `$GLOBALS` element.
const GLOBALS_ENTRY_PREFIX: &str = "GLOBALS\0=";

/// Prefix of the per-statement alias a write through a computed `$GLOBALS` key binds.
const GLOBALS_ALIAS_PREFIX: &str = "GLOBALS\0#";

/// Returns the variable name that stands for `$GLOBALS[name]`.
pub fn globals_entry_variable(name: &str) -> String {
    format!("{GLOBALS_ENTRY_PREFIX}{name}")
}

/// Returns the global a `$GLOBALS` element variable names, or `None` for any other variable.
pub fn globals_entry_name(variable: &str) -> Option<&str> {
    variable.strip_prefix(GLOBALS_ENTRY_PREFIX)
}

/// Returns the alias variable for the `$GLOBALS` write numbered `id`.
pub fn globals_alias_variable(id: u64) -> String {
    format!("{GLOBALS_ALIAS_PREFIX}{id}")
}

/// Returns whether `variable` stands for a `$GLOBALS` element.
pub fn is_globals_variable(variable: &str) -> bool {
    variable.starts_with(GLOBALS_ENTRY_PREFIX) || variable.starts_with(GLOBALS_ALIAS_PREFIX)
}
