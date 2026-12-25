//! Purpose:
//! Canonical shared builtin contracts of `PhpModule::Posix`.
//!
//! Called from:
//! - `crate::catalog_data::GROUPS`, which `crate::registry` concatenates and sorts.
//!
//! Key details:
//! - Entries are sorted by canonical lowercase PHP name.
//! - A contract belongs to the file its module (and, for the split modules, its area)
//!   names; `catalog_data`'s tests enforce the placement.
//! - Backend execution hooks do not belong in this catalog.

use crate::{Area, BuiltinContract, BuiltinId, BuiltinKind, PhpModule, TypeSpec};

/// This group's contracts, sorted by canonical lowercase PHP name.
pub(crate) static CONTRACTS: &[BuiltinContract] = &[
    BuiltinContract {
        id: BuiltinId::from_canonical_name("posix_getcwd"),
        name: "posix_getcwd",
        area: Area::System,
        module: PhpModule::Posix,
        since: None,
        kind: BuiltinKind::Function,
        params: &[],
        variadic: None,
        variadic_by_ref: false,
        min_args: None,
        max_args: None,
        arity_error: None,
        returns: TypeSpec::Union(&[TypeSpec::Str, TypeSpec::False]),
        by_ref_return: false,
        summary: "Returns the current working directory, or false on failure.",
        examples: &[],
        php_manual: Some("https://www.php.net/manual/en/function.posix-getcwd.php"),
        deprecation: None,
        extension: false,
        internal: false,
        requirements: &[],
    },
    BuiltinContract {
        id: BuiltinId::from_canonical_name("posix_getpid"),
        name: "posix_getpid",
        area: Area::System,
        module: PhpModule::Posix,
        since: None,
        kind: BuiltinKind::Function,
        params: &[],
        variadic: None,
        variadic_by_ref: false,
        min_args: None,
        max_args: None,
        arity_error: None,
        returns: TypeSpec::Int,
        by_ref_return: false,
        summary: "Returns the process id of the current process.",
        examples: &[],
        php_manual: None,
        deprecation: None,
        extension: false,
        internal: false,
        requirements: &[],
    },
];
