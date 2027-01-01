//! Purpose:
//! Canonical shared builtin contracts of `PhpModule::Elephc` in `Area::Math`.
//!
//! Called from:
//! - `crate::catalog_data::GROUPS`, which `crate::registry` concatenates and sorts.
//!
//! Key details:
//! - Entries are sorted by canonical lowercase PHP name.
//! - A contract belongs to the file its module (and, for the split modules, its area)
//!   names; `catalog_data`'s tests enforce the placement.
//! - Backend execution hooks do not belong in this catalog.

use crate::{Area, BuiltinContract, BuiltinId, BuiltinKind, ParamSpec, PhpModule, TypeSpec};

/// This group's contracts, sorted by canonical lowercase PHP name.
pub(crate) static CONTRACTS: &[BuiltinContract] = &[
    BuiltinContract {
        id: BuiltinId::from_canonical_name("clamp"),
        name: "clamp",
        area: Area::Math,
        module: PhpModule::Elephc,
        since: None,
        kind: BuiltinKind::Function,
        params: &[
            ParamSpec {
                name: "value",
                ty: TypeSpec::Mixed,
                default: None,
                by_ref: false,
            },
            ParamSpec {
                name: "min",
                ty: TypeSpec::Mixed,
                default: None,
                by_ref: false,
            },
            ParamSpec {
                name: "max",
                ty: TypeSpec::Mixed,
                default: None,
                by_ref: false,
            },
        ],
        variadic: None,
        variadic_by_ref: false,
        min_args: None,
        max_args: None,
        arity_error: None,
        returns: TypeSpec::Mixed,
        by_ref_return: false,
        summary: "Clamps a value to be within a specified range.",
        examples: &[
        ],
        php_manual: Some("https://www.php.net/manual/en/function.clamp.php"),
        deprecation: None,
        extension: true,
        internal: false,
        requirements: &[],
    },
    BuiltinContract {
        id: BuiltinId::from_canonical_name("log2"),
        name: "log2",
        area: Area::Math,
        module: PhpModule::Elephc,
        since: None,
        kind: BuiltinKind::Function,
        params: &[
            ParamSpec {
                name: "num",
                ty: TypeSpec::Float,
                default: None,
                by_ref: false,
            },
        ],
        variadic: None,
        variadic_by_ref: false,
        min_args: None,
        max_args: None,
        arity_error: None,
        returns: TypeSpec::Float,
        by_ref_return: false,
        summary: "Returns the base-2 logarithm of a number.",
        examples: &[
        ],
        php_manual: Some("https://www.php.net/manual/en/function.log2.php"),
        deprecation: None,
        extension: true,
        internal: false,
        requirements: &[],
    },
];
