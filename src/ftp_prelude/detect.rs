//! Purpose:
//! Decides whether a parsed program references PHP's `ext/ftp` function or class surface.
//!
//! Called from:
//! - `crate::ftp_prelude::inject_if_used`.
//! - `crate::autoload::prelude_probe::autoloaded_preludes`, through
//!   `crate::ftp_prelude::program_uses_surface`.
//!
//! Key details:
//! - Runs before name resolution, so names are raw source text and PHP function and
//!   class lookup is case-insensitive. A function name counts whether it is called,
//!   passed as a callable string, or probed with `function_exists()`.
//! - The function set is exact, taken from the shared contract catalog: a user function
//!   such as `ftp_helper()` does not inject the surface or link the bridge.
//! - The `FTP_*` constants are predefined and need no declaration, so a program that
//!   only reads them stays bridge-free; an `extension_loaded('ftp')` query names the
//!   extension, not an ftp function or class, so it does not inject the surface either.
//! - An opaque `eval()` does not inject the surface: like tidy, dynamic-only use opts in
//!   with `--with-ftp`, so ordinary eval programs never link a network client.
//! - Soundness beats precision: a missed reference removes declarations a valid program
//!   needs, while a false positive only adds declarations the pruner removes again.

use elephc_builtin_contract::{contracts, PhpModule};

use crate::parser::ast::Stmt;

/// The canonical lowercase name of `FTP\Connection`.
const CONNECTION_CLASS: &str = "ftp\\connection";

/// Returns the catalogued `ftp_*` function names.
fn function_names() -> impl Iterator<Item = &'static str> {
    contracts()
        .iter()
        .filter(|contract| contract.module == PhpModule::Ftp && !contract.internal)
        .map(|contract| contract.name)
}

/// Returns whether `name`, a possibly qualified function name, ends in a catalogued one.
///
/// Only the last segment is compared, so `ftp_pwd`, `\\ftp_pwd` and a namespaced call that
/// falls back to the global function all match.
fn names_ftp_function(name: &str) -> bool {
    let segment = name.rsplit('\\').next().unwrap_or(name);
    function_names().any(|candidate| segment.eq_ignore_ascii_case(candidate))
}

/// Returns whether any statement references the ftp surface.
pub(super) fn program_uses_ftp(program: &[Stmt]) -> bool {
    let usage = crate::prelude_prune::usage::collect(program);
    usage.classes.contains(CONNECTION_CLASS)
        || usage.referenced_literals.contains(CONNECTION_CLASS)
        || usage.functions.iter().any(|name| names_ftp_function(name))
        || usage
            .referenced_literals
            .iter()
            .any(|name| names_ftp_function(name))
        || usage
            .callable_slot_literals
            .iter()
            .any(|name| names_ftp_function(name))
}

#[cfg(test)]
mod tests {
    //! Purpose:
    //! Detection tests for the ftp prelude trigger.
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
        assert!(program_uses_ftp(&parse("<?php $c = ftp_connect('host');")));
        assert!(program_uses_ftp(&parse("<?php $c = FTP_Connect('host');")));
        assert!(program_uses_ftp(&parse("<?php namespace App; $c = \\ftp_ssl_connect('host');")));
        assert!(program_uses_ftp(&parse("<?php function f($c) { return ftp_pwd($c); }")));
    }

    /// A callable string or an existence probe is a reference too.
    #[test]
    fn detects_callable_strings_and_probes() {
        assert!(program_uses_ftp(&parse("<?php var_dump(function_exists('ftp_connect'));")));
        assert!(program_uses_ftp(&parse("<?php array_map('ftp_close', $connections);")));
    }

    /// The class is referenced by a type, `instanceof`, `new`, an import or a class probe.
    #[test]
    fn detects_the_connection_class() {
        assert!(program_uses_ftp(&parse("<?php function f(FTP\\Connection $c) {}")));
        assert!(program_uses_ftp(&parse("<?php var_dump($x instanceof \\FTP\\Connection);")));
        assert!(program_uses_ftp(&parse("<?php use FTP\\Connection; function f(Connection $c) {}")));
        assert!(program_uses_ftp(&parse("<?php new FTP\\Connection();")));
        assert!(program_uses_ftp(&parse("<?php var_dump(class_exists('FTP\\\\Connection'));")));
    }

    /// Constants, look-alike user functions and unrelated programs stay bridge-free.
    #[test]
    fn ignores_programs_without_the_surface() {
        assert!(!program_uses_ftp(&parse("<?php echo FTP_BINARY, FTP_ASCII;")));
        assert!(!program_uses_ftp(&parse("<?php var_dump(extension_loaded('ftp'));")));
        assert!(!program_uses_ftp(&parse("<?php function ftp_helper() {} ftp_helper();")));
        assert!(!program_uses_ftp(&parse("<?php echo file_get_contents('ftp://example.org/x');")));
        assert!(!program_uses_ftp(&parse("<?php echo 'hello';")));
    }
}
