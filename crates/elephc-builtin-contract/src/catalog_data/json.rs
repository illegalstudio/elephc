//! Purpose:
//! Canonical shared builtin contracts of `PhpModule::Json`.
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
        id: BuiltinId::from_canonical_name("json_decode"),
        name: "json_decode",
        area: Area::System,
        module: PhpModule::Json,
        since: None,
        kind: BuiltinKind::Function,
        params: &[
            ParamSpec {
                name: "json",
                ty: TypeSpec::Str,
                default: None,
                by_ref: false,
            },
            ParamSpec {
                name: "associative",
                ty: TypeSpec::Nullable(&TypeSpec::Bool),
                default: Some(DefaultSpec::Null),
                by_ref: false,
            },
            ParamSpec {
                name: "depth",
                ty: TypeSpec::Int,
                default: Some(DefaultSpec::Int(512)),
                by_ref: false,
            },
            ParamSpec {
                name: "flags",
                ty: TypeSpec::Int,
                default: Some(DefaultSpec::Int(0)),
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
        summary: "Decodes a JSON string.",
        examples: &[
        ],
        php_manual: None,
        deprecation: None,
        extension: false,
        internal: false,
        requirements: &[],
    },
    BuiltinContract {
        id: BuiltinId::from_canonical_name("json_encode"),
        name: "json_encode",
        area: Area::System,
        module: PhpModule::Json,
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
                name: "flags",
                ty: TypeSpec::Int,
                default: Some(DefaultSpec::Int(0)),
                by_ref: false,
            },
            ParamSpec {
                name: "depth",
                ty: TypeSpec::Int,
                default: Some(DefaultSpec::Int(512)),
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
        summary: "Returns the JSON representation of a value.",
        examples: &[
        ],
        php_manual: None,
        deprecation: None,
        extension: false,
        internal: false,
        requirements: &[],
    },
    BuiltinContract {
        id: BuiltinId::from_canonical_name("json_last_error"),
        name: "json_last_error",
        area: Area::System,
        module: PhpModule::Json,
        since: None,
        kind: BuiltinKind::Function,
        params: &[
        ],
        variadic: None,
        variadic_by_ref: false,
        min_args: None,
        max_args: None,
        arity_error: None,
        returns: TypeSpec::Int,
        by_ref_return: false,
        summary: "Returns the last error (if any) occurred during the last JSON encoding/decoding.",
        examples: &[
        ],
        php_manual: None,
        deprecation: None,
        extension: false,
        internal: false,
        requirements: &[],
    },
    BuiltinContract {
        id: BuiltinId::from_canonical_name("json_last_error_msg"),
        name: "json_last_error_msg",
        area: Area::System,
        module: PhpModule::Json,
        since: None,
        kind: BuiltinKind::Function,
        params: &[
        ],
        variadic: None,
        variadic_by_ref: false,
        min_args: None,
        max_args: None,
        arity_error: None,
        returns: TypeSpec::Str,
        by_ref_return: false,
        summary: "Returns the error string of the last json_encode() or json_decode() call.",
        examples: &[
        ],
        php_manual: None,
        deprecation: None,
        extension: false,
        internal: false,
        requirements: &[],
    },
    BuiltinContract {
        id: BuiltinId::from_canonical_name("json_validate"),
        name: "json_validate",
        area: Area::System,
        module: PhpModule::Json,
        since: None,
        kind: BuiltinKind::Function,
        params: &[
            ParamSpec {
                name: "json",
                ty: TypeSpec::Str,
                default: None,
                by_ref: false,
            },
            ParamSpec {
                name: "depth",
                ty: TypeSpec::Int,
                default: Some(DefaultSpec::Int(512)),
                by_ref: false,
            },
            ParamSpec {
                name: "flags",
                ty: TypeSpec::Int,
                default: Some(DefaultSpec::Int(0)),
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
        summary: "Checks if a string contains valid JSON.",
        examples: &[
        ],
        php_manual: None,
        deprecation: None,
        extension: false,
        internal: false,
        requirements: &[],
    },
];
