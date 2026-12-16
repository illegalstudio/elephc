//! Purpose:
//! Canonical shared builtin contracts of `PhpModule::Pdo`.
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
        id: BuiltinId::from_canonical_name("pdo_drivers"),
        name: "pdo_drivers",
        area: Area::Pdo,
        module: PhpModule::Pdo,
        since: None,
        kind: BuiltinKind::PreludeProvided,
        params: &[
        ],
        variadic: None,
        variadic_by_ref: false,
        min_args: None,
        max_args: None,
        arity_error: None,
        returns: TypeSpec::Array,
        by_ref_return: false,
        summary: "Returns the names of the PDO drivers this build provides.",
        examples: &[
        ],
        php_manual: Some("https://www.php.net/manual/en/function.pdo-drivers.php"),
        deprecation: None,
        extension: false,
        internal: false,
        requirements: &[],
    },
];
