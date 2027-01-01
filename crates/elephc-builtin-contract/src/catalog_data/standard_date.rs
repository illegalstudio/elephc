//! Purpose:
//! Canonical shared builtin contracts of `PhpModule::Standard` in `Area::Date`.
//!
//! Called from:
//! - `crate::catalog_data::GROUPS`, which `crate::registry` concatenates and sorts.
//!
//! Key details:
//! - Entries are sorted by canonical lowercase PHP name.
//! - A contract belongs to the file its module (and, for the split modules, its area)
//!   names; `catalog_data`'s tests enforce the placement.
//! - Backend execution hooks do not belong in this catalog.

use crate::{
    Area, BuiltinContract, BuiltinId, BuiltinKind, DefaultSpec, ParamSpec, PhpModule, TypeSpec,
};

/// This group's contracts, sorted by canonical lowercase PHP name.
pub(crate) static CONTRACTS: &[BuiltinContract] = &[
    BuiltinContract {
        id: BuiltinId::from_canonical_name("gettimeofday"),
        name: "gettimeofday",
        area: Area::Date,
        module: PhpModule::Standard,
        since: None,
        kind: BuiltinKind::NameResolverRewrite,
        params: &[
            ParamSpec {
                name: "as_float",
                ty: TypeSpec::Bool,
                default: Some(DefaultSpec::Bool(false)),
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
        summary: "Returns the current time as an array of parts, or as a float.",
        examples: &[
        ],
        php_manual: Some("https://www.php.net/manual/en/function.gettimeofday.php"),
        deprecation: None,
        extension: false,
        internal: false,
        requirements: &[],
    },
    BuiltinContract {
        id: BuiltinId::from_canonical_name("strptime"),
        name: "strptime",
        area: Area::Date,
        module: PhpModule::Standard,
        since: None,
        kind: BuiltinKind::NameResolverRewrite,
        params: &[
            ParamSpec {
                name: "timestamp",
                ty: TypeSpec::Str,
                default: None,
                by_ref: false,
            },
            ParamSpec {
                name: "format",
                ty: TypeSpec::Str,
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
        summary: "Parses a time string against a strftime format. Deprecated since PHP 8.1.",
        examples: &[
        ],
        php_manual: Some("https://www.php.net/manual/en/function.strptime.php"),
        deprecation: None,
        extension: false,
        internal: false,
        requirements: &[],
    },
];
