//! Purpose:
//! Canonical shared builtin contracts of `PhpModule::Hash`.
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
        id: BuiltinId::from_canonical_name("hash"),
        name: "hash",
        area: Area::String,
        module: PhpModule::Hash,
        since: None,
        kind: BuiltinKind::Function,
        params: &[
            ParamSpec {
                name: "algo",
                ty: TypeSpec::Str,
                default: None,
                by_ref: false,
            },
            ParamSpec {
                name: "data",
                ty: TypeSpec::Str,
                default: None,
                by_ref: false,
            },
            ParamSpec {
                name: "binary",
                ty: TypeSpec::Bool,
                default: Some(DefaultSpec::Bool(false)),
                by_ref: false,
            },
            ParamSpec {
                name: "options",
                ty: TypeSpec::Array,
                default: Some(DefaultSpec::EmptyArray),
                by_ref: false,
            },
        ],
        variadic: None,
        variadic_by_ref: false,
        min_args: None,
        max_args: Some(3),
        arity_error: Some(
            "hash() takes 2 to 4 arguments (2 or 3 when called through a callable)",
        ),
        returns: TypeSpec::Str,
        by_ref_return: false,
        summary: "Generates a hash value using the given algorithm.",
        examples: &[
        ],
        php_manual: Some("https://www.php.net/manual/en/function.hash.php"),
        deprecation: None,
        extension: false,
        internal: false,
        requirements: &[],
    },
    BuiltinContract {
        id: BuiltinId::from_canonical_name("hash_algos"),
        name: "hash_algos",
        area: Area::String,
        module: PhpModule::Hash,
        since: None,
        kind: BuiltinKind::Function,
        params: &[
        ],
        variadic: None,
        variadic_by_ref: false,
        min_args: None,
        max_args: None,
        arity_error: None,
        returns: TypeSpec::Mixed,
        by_ref_return: false,
        summary: "Returns an array of supported hashing algorithm names.",
        examples: &[
        ],
        php_manual: Some("https://www.php.net/manual/en/function.hash-algos.php"),
        deprecation: None,
        extension: false,
        internal: false,
        requirements: &[],
    },
    BuiltinContract {
        id: BuiltinId::from_canonical_name("hash_equals"),
        name: "hash_equals",
        area: Area::String,
        module: PhpModule::Hash,
        since: None,
        kind: BuiltinKind::Function,
        params: &[
            ParamSpec {
                name: "known_string",
                ty: TypeSpec::Str,
                default: None,
                by_ref: false,
            },
            ParamSpec {
                name: "user_string",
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
        summary: "Compares two strings using a constant-time algorithm.",
        examples: &[
        ],
        php_manual: Some("https://www.php.net/manual/en/function.hash-equals.php"),
        deprecation: None,
        extension: false,
        internal: false,
        requirements: &[],
    },
    BuiltinContract {
        id: BuiltinId::from_canonical_name("hash_file"),
        name: "hash_file",
        area: Area::Io,
        module: PhpModule::Hash,
        since: None,
        kind: BuiltinKind::Function,
        params: &[
            ParamSpec {
                name: "algo",
                ty: TypeSpec::Str,
                default: None,
                by_ref: false,
            },
            ParamSpec {
                name: "filename",
                ty: TypeSpec::Str,
                default: None,
                by_ref: false,
            },
            ParamSpec {
                name: "binary",
                ty: TypeSpec::Bool,
                default: Some(DefaultSpec::Bool(false)),
                by_ref: false,
            },
            ParamSpec {
                name: "options",
                ty: TypeSpec::Array,
                default: Some(DefaultSpec::EmptyArray),
                by_ref: false,
            },
        ],
        variadic: None,
        variadic_by_ref: false,
        min_args: None,
        max_args: Some(3),
        arity_error: Some(
            "hash_file() takes 2 to 4 arguments (2 or 3 when called through a callable)",
        ),
        returns: TypeSpec::Mixed,
        by_ref_return: false,
        summary: "Generates a hash value using the contents of a given file.",
        examples: &[
        ],
        php_manual: Some("function.hash-file"),
        deprecation: None,
        extension: false,
        internal: false,
        requirements: &[],
    },
    BuiltinContract {
        id: BuiltinId::from_canonical_name("hash_hmac"),
        name: "hash_hmac",
        area: Area::String,
        module: PhpModule::Hash,
        since: None,
        kind: BuiltinKind::Function,
        params: &[
            ParamSpec {
                name: "algo",
                ty: TypeSpec::Str,
                default: None,
                by_ref: false,
            },
            ParamSpec {
                name: "data",
                ty: TypeSpec::Str,
                default: None,
                by_ref: false,
            },
            ParamSpec {
                name: "key",
                ty: TypeSpec::Str,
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
        summary: "Generates a keyed hash value using the HMAC method.",
        examples: &[
        ],
        php_manual: Some("https://www.php.net/manual/en/function.hash-hmac.php"),
        deprecation: None,
        extension: false,
        internal: false,
        requirements: &[],
    },
];
