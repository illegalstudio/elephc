//! Purpose:
//! Canonical shared builtin contracts of `PhpModule::Elephc` in `Area::Types`.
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
        id: BuiltinId::from_canonical_name("is_real"),
        name: "is_real",
        area: Area::Types,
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
        ],
        variadic: None,
        variadic_by_ref: false,
        min_args: None,
        max_args: None,
        arity_error: None,
        returns: TypeSpec::Bool,
        by_ref_return: false,
        summary: "Alias of is_float().",
        examples: &[
        ],
        php_manual: Some("function.is-real"),
        deprecation: None,
        extension: true,
        internal: false,
        requirements: &[],
    },
];
