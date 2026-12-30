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
//!   only reads them stays bridge-free.
//! - An opaque `eval()` does not inject the surface: like tidy, dynamic-only use opts in
//!   with `--with-ftp`, so ordinary eval programs never link a network client.
//! - Soundness beats precision: a missed reference removes declarations a valid program
//!   needs, while a false positive only adds declarations the pruner removes again.

use elephc_builtin_contract::{contracts, PhpModule};

use elephc_chopper::syntax::parser::ast::Stmt;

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
pub fn program_uses_ftp(program: &[Stmt]) -> bool {
    let usage = crate::prelude_prune::usage::collect(program);
    usage.classes.contains(CONNECTION_CLASS)
        || usage.literals.contains(CONNECTION_CLASS)
        || usage.functions.iter().any(|name| names_ftp_function(name))
        || usage.literals.iter().any(|name| names_ftp_function(name))
        || usage
            .callable_slot_literals
            .iter()
            .any(|name| names_ftp_function(name))
}


