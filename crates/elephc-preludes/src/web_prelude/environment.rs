//! Purpose:
//! Determines whether a web program can observe its process-environment superglobal.
//!
//! Called from:
//! - `super::inject_if_web_on_compiler_stack` and `super::program_observes_environment`.
//! - `super::application::inject_on_compiler_stack` for application request preparation.
//!
//! Key details:
//! - Direct observers scan all declarations; opaque callable demand excludes unreferenced helpers.
//! - Eval and variable-table inspection retain the complete per-request environment copy.
//! - The pipeline also checks the autoload probe, since class files arrive after web injection.
//! - Computed or escaped call targets retain population; simple literal and closure calls can omit it.

use elephc_chopper::syntax::parser::ast::Stmt;
use crate::prelude_prune::usage::{self, Usage};

/// Retains population for direct storage access and indirect variable-table observers.
/// `getenv()` reads the process environment independently and needs no PHP array copy.
pub fn is_observable(program: &[Stmt], usage: &Usage) -> bool {
    ["_ENV", "GLOBALS"].iter().any(|name| {
        usage.variables.contains(*name) || usage.storage_variables.contains(*name)
    }) || ["eval", "get_defined_vars", "compact"].iter().any(|name| usage.references(name))
        || ["eval", "get_defined_vars"].iter().any(|name| usage.literals.contains(*name))
        || (usage.callable_names.has_unknown_target()
            && usage::has_reachable_unknown_callable(program, usage))
}


