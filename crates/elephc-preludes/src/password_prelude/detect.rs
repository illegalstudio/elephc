//! Purpose:
//! Decides whether a parsed program references the core password surface.
//!
//! Called from:
//! - `crate::password_prelude::inject_if_used`.
//!
//! Key details:
//! - Matches `password_*` calls and `PASSWORD_*` constants, but deliberately not the
//!   Argon2-only names: those additionally require the sodium prelude, which its own
//!   detector decides.
//! - A password function named indirectly still counts: a literal kept by a declared
//!   `callable` or assigned to a variable the program later invokes needs the same
//!   declarations, exactly like the direct call.

use elephc_chopper::syntax::parser::ast::Stmt;

/// Returns whether `name` names a core password provider function.
fn is_password_function(name: &str) -> bool {
    name.rsplit('\\')
        .next()
        .is_some_and(|segment| elephc_builtin_contract::PASSWORD_FUNCTIONS
            .iter()
            .any(|candidate| segment.eq_ignore_ascii_case(candidate)))
}

/// Returns whether any top-level statement references the core password surface.
pub fn program_uses_password(program: &[Stmt]) -> bool {
    let usage = crate::prelude_prune::usage::collect(program);
    usage.functions.iter().any(|name| is_password_function(name))
        || usage.callable_slot_literals.iter().any(|name| is_password_function(name))
        || (usage.dynamic_function_call
            && usage.literals.iter().any(|name| is_password_function(name)))
        || usage.constants.iter().any(|name| name.starts_with("PASSWORD_"))
}
