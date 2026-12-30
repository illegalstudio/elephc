//! Purpose:
//! Decides whether a parsed program references PHP's `ext/readline` function surface.
//!
//! Called from:
//! - `crate::readline_prelude::inject_if_used`.
//! - `crate::autoload::prelude_probe::autoloaded_preludes`, through
//!   `crate::readline_prelude::program_uses_surface`.
//!
//! Key details:
//! - Runs before name resolution, so names are raw source text and PHP function lookup
//!   is case-insensitive. A function name counts whether it is called, passed as a
//!   callable string, or probed with `function_exists()`.
//! - The function set is exact, taken from the shared contract catalog: a user function
//!   such as `readline_helper()` does not inject the surface or link the bridge.
//! - `READLINE_LIB` is predefined and needs no declaration, so a program that only
//!   reads it stays bridge-free.
//! - An opaque `eval()` does not inject the surface: dynamic-only use opts in with
//!   `--with-readline`, so ordinary eval programs never link a line editor.
//! - Soundness beats precision: a missed reference removes declarations a valid program
//!   needs, while a false positive only adds declarations the pruner removes again.

use elephc_builtin_contract::{contracts, PhpModule};

use elephc_chopper::syntax::parser::ast::Stmt;

/// Returns the catalogued `readline*` function names.
fn function_names() -> impl Iterator<Item = &'static str> {
    contracts()
        .iter()
        .filter(|contract| contract.module == PhpModule::Readline && !contract.internal)
        .map(|contract| contract.name)
}

/// Returns whether `name`, a possibly qualified function name, ends in a catalogued one.
///
/// Only the last segment is compared, so `readline`, `\\readline` and a namespaced call
/// that falls back to the global function all match.
fn names_readline_function(name: &str) -> bool {
    let segment = name.rsplit('\\').next().unwrap_or(name);
    function_names().any(|candidate| segment.eq_ignore_ascii_case(candidate))
}

/// Returns whether any statement references the readline surface.
pub fn program_uses_readline(program: &[Stmt]) -> bool {
    let usage = crate::prelude_prune::usage::collect(program);
    usage.functions.iter().any(|name| names_readline_function(name))
        || usage.literals.iter().any(|name| names_readline_function(name))
        || usage
            .callable_slot_literals
            .iter()
            .any(|name| names_readline_function(name))
}


