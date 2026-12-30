//! Purpose:
//! Decides whether a parsed program references the sodium or core password provider surface.
//!
//! Called from:
//! - `crate::sodium_prelude::inject_if_used`.
//!
//! Key details:
//! - Runs before name resolution, so names are raw source text and PHP function/class
//!   lookup is case-insensitive. Only the unqualified last segment is compared, which
//!   matches `sodium_bin2hex`, `\sodium_bin2hex` and `\App\sodium_bin2hex`.
//! - The function set is exact, never a prefix: `sodium_chloride` or a user function
//!   named `sodium_helper` must not inject the surface or link the bridge. Core
//!   `password_*` calls do not force sodium; only the Argon2 constants/strings do.
//! - A sodium function named indirectly still counts: a literal kept by a declared
//!   `callable` (`apply('sodium_bin2hex')`) or assigned to a variable the program later
//!   invokes (`$f = 'sodium_memzero'; $f($z)`) needs the same prelude declarations.
//! - Soundness beats precision here: a missed reference would remove declarations a
//!   valid program needs, while a false positive only adds harmless declarations.

use elephc_chopper::syntax::parser::ast::Stmt;

/// Returns whether `name` names a PHP-visible sodium function, ignoring case and namespace.
fn is_sodium_function(name: &str) -> bool {
    name.rsplit('\\')
        .next()
        .is_some_and(|segment| elephc_builtin_contract::SODIUM_FUNCTIONS
            .iter()
            .any(|candidate| segment.eq_ignore_ascii_case(candidate)))
}

/// Returns whether `name` names a core password provider function, ignoring case and namespace.
fn is_password_function(name: &str) -> bool {
    name.rsplit('\\')
        .next()
        .is_some_and(|segment| elephc_builtin_contract::PASSWORD_FUNCTIONS
            .iter()
            .any(|candidate| segment.eq_ignore_ascii_case(candidate)))
}

/// Returns whether any top-level statement references the sodium surface.
pub fn program_uses_sodium(program: &[Stmt]) -> bool {
    let usage = crate::prelude_prune::usage::collect(program);
    // A bare `"argon2i"` string is only a sodium reference when the program also reaches
    // the password provider: an unrelated help text must not link libsodium.
    let uses_password = usage.functions.iter().any(|name| is_password_function(name))
        || usage.callable_slot_literals.iter().any(|name| is_password_function(name))
        || (usage.dynamic_function_call
            && usage.literals.iter().any(|name| is_password_function(name)));
    usage.password_integer_argon2
        || usage.functions.iter().any(|name| is_sodium_function(name))
        || usage.callable_slot_literals.iter().any(|name| is_sodium_function(name))
        || (usage.dynamic_function_call
            && usage.literals.iter().any(|name| is_sodium_function(name)))
        || usage.constants.iter().any(|name| {
            name.starts_with("SODIUM_")
                || matches!(
                    name.as_str(),
                    "PASSWORD_ARGON2I"
                        | "PASSWORD_ARGON2ID"
                        | "PASSWORD_ARGON2_PROVIDER"
                        | "PASSWORD_ARGON2_DEFAULT_MEMORY_COST"
                        | "PASSWORD_ARGON2_DEFAULT_TIME_COST"
                        | "PASSWORD_ARGON2_DEFAULT_THREADS"
                )
        }) || usage.classes.iter().any(|name| {
            name.rsplit('\\')
                .next()
                .is_some_and(|segment| segment.eq_ignore_ascii_case("SodiumException"))
        }) || (uses_password && usage.literals.iter().any(|literal| {
            literal.eq_ignore_ascii_case("argon2i") || literal.eq_ignore_ascii_case("argon2id")
        }))
}
