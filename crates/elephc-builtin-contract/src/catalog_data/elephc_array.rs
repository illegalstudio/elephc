//! Purpose:
//! Canonical shared builtin contracts of `PhpModule::Elephc` in `Area::Array`.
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
    Area, BuiltinContract, BuiltinId, BuiltinKind, ParamSpec, PhpModule, TypeSpec,
};

/// This group's contracts, sorted by canonical lowercase PHP name.
pub(crate) static CONTRACTS: &[BuiltinContract] = &[
    BuiltinContract {
        id: BuiltinId::from_canonical_name("__elephc_array_has_refs"),
        name: "__elephc_array_has_refs",
        area: Area::Array,
        module: PhpModule::Elephc,
        since: None,
        kind: BuiltinKind::Function,
        params: &[
            ParamSpec {
                name: "array",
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
        summary: "Reports whether an array holds at least one element that is a PHP reference. The array preludes bind their result entries by reference only when it does.",
        examples: &[
        ],
        php_manual: None,
        deprecation: None,
        extension: false,
        internal: true,
        requirements: &[],
    },
    BuiltinContract {
        id: BuiltinId::from_canonical_name("__elephc_array_merge_packed"),
        name: "__elephc_array_merge_packed",
        area: Area::Array,
        module: PhpModule::Elephc,
        since: None,
        kind: BuiltinKind::Function,
        params: &[
            ParamSpec {
                name: "first",
                ty: TypeSpec::Mixed,
                default: None,
                by_ref: false,
            },
            ParamSpec {
                name: "second",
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
        summary: "Merges two boxed packed lists with the native list copy and answers null when the gradual array_merge() prelude must decide instead: an operand that is not a packed list, two non-empty lists of different element layouts, or boxed slots holding a reference.",
        examples: &[
        ],
        php_manual: None,
        deprecation: None,
        extension: false,
        internal: true,
        requirements: &[],
    },
    BuiltinContract {
        id: BuiltinId::from_canonical_name("__elephc_array_pad_packed"),
        name: "__elephc_array_pad_packed",
        area: Area::Array,
        module: PhpModule::Elephc,
        since: None,
        kind: BuiltinKind::Function,
        params: &[
            ParamSpec {
                name: "array",
                ty: TypeSpec::Mixed,
                default: None,
                by_ref: false,
            },
            ParamSpec {
                name: "length",
                ty: TypeSpec::Int,
                default: None,
                by_ref: false,
            },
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
        returns: TypeSpec::Mixed,
        by_ref_return: false,
        summary: "Pads a boxed packed list with the typed array_pad() copy and answers null when the gradual array_pad() prelude must decide instead: an operand that is not a packed list, a string list, a pad value of another kind than the list's elements, or boxed slots holding a reference.",
        examples: &[
        ],
        php_manual: None,
        deprecation: None,
        extension: false,
        internal: true,
        requirements: &[],
    },
];
