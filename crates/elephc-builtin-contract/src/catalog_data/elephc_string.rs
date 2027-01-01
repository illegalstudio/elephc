//! Purpose:
//! Canonical shared builtin contracts of `PhpModule::Elephc` in `Area::String`.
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
        id: BuiltinId::from_canonical_name("__elephc_hash_ctx_copy"),
        name: "__elephc_hash_ctx_copy",
        area: Area::String,
        module: PhpModule::Elephc,
        since: None,
        kind: BuiltinKind::Function,
        params: &[
            ParamSpec {
                name: "context",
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
        summary: "Clones a raw incremental hashing context for the hash prelude.",
        examples: &[
        ],
        php_manual: None,
        deprecation: None,
        extension: false,
        internal: true,
        requirements: &[],
    },
    BuiltinContract {
        id: BuiltinId::from_canonical_name("__elephc_hash_ctx_final"),
        name: "__elephc_hash_ctx_final",
        area: Area::String,
        module: PhpModule::Elephc,
        since: None,
        kind: BuiltinKind::Function,
        params: &[
            ParamSpec {
                name: "context",
                ty: TypeSpec::Mixed,
                default: None,
                by_ref: false,
            },
            ParamSpec {
                name: "binary",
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
        returns: TypeSpec::Str,
        by_ref_return: false,
        summary: "Finalizes a raw incremental hashing context for the hash prelude.",
        examples: &[
        ],
        php_manual: None,
        deprecation: None,
        extension: false,
        internal: true,
        requirements: &[],
    },
    BuiltinContract {
        id: BuiltinId::from_canonical_name("__elephc_hash_ctx_init"),
        name: "__elephc_hash_ctx_init",
        area: Area::String,
        module: PhpModule::Elephc,
        since: None,
        kind: BuiltinKind::Function,
        params: &[
            ParamSpec {
                name: "algo",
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
        summary: "Opens a raw incremental hashing context for the hash prelude.",
        examples: &[
        ],
        php_manual: None,
        deprecation: None,
        extension: false,
        internal: true,
        requirements: &[],
    },
    BuiltinContract {
        id: BuiltinId::from_canonical_name("__elephc_hash_ctx_update"),
        name: "__elephc_hash_ctx_update",
        area: Area::String,
        module: PhpModule::Elephc,
        since: None,
        kind: BuiltinKind::Function,
        params: &[
            ParamSpec {
                name: "context",
                ty: TypeSpec::Mixed,
                default: None,
                by_ref: false,
            },
            ParamSpec {
                name: "data",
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
        returns: TypeSpec::Bool,
        by_ref_return: false,
        summary: "Pumps data into a raw incremental hashing context for the hash prelude.",
        examples: &[
        ],
        php_manual: None,
        deprecation: None,
        extension: false,
        internal: true,
        requirements: &[],
    },
    BuiltinContract {
        id: BuiltinId::from_canonical_name("__elephc_string_copy"),
        name: "__elephc_string_copy",
        area: Area::String,
        module: PhpModule::Elephc,
        since: None,
        kind: BuiltinKind::Function,
        params: &[
            ParamSpec {
                name: "value",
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
        returns: TypeSpec::Str,
        by_ref_return: false,
        summary: "Internal owned heap copy of a string, without concat scratch.",
        examples: &[],
        php_manual: None,
        deprecation: None,
        extension: false,
        internal: true,
        requirements: &[],
    },
    BuiltinContract {
        id: BuiltinId::from_canonical_name("grapheme_strrev"),
        name: "grapheme_strrev",
        area: Area::String,
        module: PhpModule::Elephc,
        since: None,
        kind: BuiltinKind::Function,
        params: &[
            ParamSpec {
                name: "string",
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
        summary: "Reverses a string by grapheme cluster, returning false on failure.",
        examples: &[
        ],
        php_manual: Some("https://www.php.net/manual/en/function.grapheme-strrev.php"),
        deprecation: None,
        extension: true,
        internal: false,
        requirements: &[],
    },
];
