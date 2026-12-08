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
//!   reads it stays bridge-free; an `extension_loaded('readline')` query names the
//!   extension, not the readline function, so it does not inject the surface either.
//! - An opaque `eval()` does not inject the surface: dynamic-only use opts in with
//!   `--with-readline`, so ordinary eval programs never link a line editor.
//! - Soundness beats precision: a missed reference removes declarations a valid program
//!   needs, while a false positive only adds declarations the pruner removes again.

use elephc_builtin_contract::{contracts, PhpModule};

use crate::parser::ast::Stmt;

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
pub(super) fn program_uses_readline(program: &[Stmt]) -> bool {
    let usage = crate::prelude_prune::usage::collect(program);
    usage.functions.iter().any(|name| names_readline_function(name))
        || usage
            .referenced_literals
            .iter()
            .any(|name| names_readline_function(name))
        || usage
            .callable_slot_literals
            .iter()
            .any(|name| names_readline_function(name))
}

#[cfg(test)]
mod tests {
    //! Purpose:
    //! Detection tests for the readline prelude trigger.
    //!
    //! Called from:
    //! - `cargo test` through Rust's test harness.
    //!
    //! Key details:
    //! - Each fixture is parsed the way the pipeline parses user source, before name
    //!   resolution, which is the state the detector runs in.

    use super::*;

    /// Parses `source` into the statement list the detector receives.
    fn parse(source: &str) -> Vec<Stmt> {
        let tokens = crate::lexer::tokenize(source).expect("fixture must tokenize");
        crate::parser::parse(&tokens).expect("fixture must parse")
    }

    /// A direct call, in any letter case or namespace, triggers injection.
    #[test]
    fn detects_function_calls() {
        assert!(program_uses_readline(&parse("<?php $line = readline('> ');")));
        assert!(program_uses_readline(&parse("<?php ReadLine_Add_History('x');")));
        assert!(program_uses_readline(&parse("<?php namespace App; \\readline_info();")));
        assert!(program_uses_readline(&parse("<?php namespace App; readline_list_history();")));
        assert!(program_uses_readline(&parse("<?php function f() { readline_redisplay(); }")));
    }

    /// A callable string or an existence probe is a reference too.
    #[test]
    fn detects_callable_strings_and_probes() {
        assert!(program_uses_readline(&parse("<?php var_dump(function_exists('readline'));")));
        assert!(program_uses_readline(&parse("<?php $f = 'readline_info'; $f();")));
        assert!(program_uses_readline(&parse("<?php array_map('readline_add_history', $lines);")));
    }

    /// The constant, look-alike user functions and unrelated programs stay bridge-free.
    #[test]
    fn ignores_programs_without_the_surface() {
        assert!(!program_uses_readline(&parse("<?php echo READLINE_LIB;")));
        assert!(!program_uses_readline(&parse("<?php var_dump(extension_loaded('readline'));")));
        assert!(!program_uses_readline(&parse("<?php var_dump(extension_loaded('read' . 'line'));")));
        assert!(!program_uses_readline(&parse("<?php function readline_helper() {} readline_helper();")));
        assert!(!program_uses_readline(&parse("<?php echo fgets(STDIN);")));
        assert!(!program_uses_readline(&parse("<?php echo 'hello';")));
    }
}
