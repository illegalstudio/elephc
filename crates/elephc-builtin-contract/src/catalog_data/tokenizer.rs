//! Purpose:
//! Canonical shared builtin contracts of `PhpModule::Tokenizer`.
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
        id: BuiltinId::from_canonical_name("token_get_all"),
        name: "token_get_all",
        area: Area::String,
        module: PhpModule::Tokenizer,
        since: None,
        kind: BuiltinKind::PreludeProvided,
        params: &[
            ParamSpec { name: "code", ty: TypeSpec::Str, default: None, by_ref: false },
            ParamSpec { name: "flags", ty: TypeSpec::Int, default: Some(DefaultSpec::Int(0)), by_ref: false },
        ],
        variadic: None,
        variadic_by_ref: false,
        min_args: None,
        max_args: None,
        arity_error: None,
        returns: TypeSpec::Array,
        by_ref_return: false,
        summary: "Split PHP source into tokens while preserving its original bytes.",
        examples: &[],
        php_manual: Some("https://www.php.net/manual/en/function.token-get-all.php"),
        deprecation: None,
        extension: false,
        internal: false,
        requirements: &[],
    },
    BuiltinContract {
        id: BuiltinId::from_canonical_name("token_name"),
        name: "token_name",
        area: Area::String,
        module: PhpModule::Tokenizer,
        since: None,
        kind: BuiltinKind::PreludeProvided,
        params: &[
            ParamSpec { name: "id", ty: TypeSpec::Int, default: None, by_ref: false },
        ],
        variadic: None,
        variadic_by_ref: false,
        min_args: None,
        max_args: None,
        arity_error: None,
        returns: TypeSpec::Str,
        by_ref_return: false,
        summary: "Get the symbolic name of a PHP token identifier.",
        examples: &[],
        php_manual: Some("https://www.php.net/manual/en/function.token-name.php"),
        deprecation: None,
        extension: false,
        internal: false,
        requirements: &[],
    },
];
