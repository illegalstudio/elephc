//! Purpose:
//! Canonical shared builtin contracts of `PhpModule::Zlib`.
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
        id: BuiltinId::from_canonical_name("gzcompress"),
        name: "gzcompress",
        area: Area::String,
        module: PhpModule::Zlib,
        since: None,
        kind: BuiltinKind::Function,
        params: &[
            ParamSpec {
                name: "data",
                ty: TypeSpec::Str,
                default: None,
                by_ref: false,
            },
            ParamSpec {
                name: "level",
                ty: TypeSpec::Int,
                default: Some(DefaultSpec::Int(-1)),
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
        summary: "Compress a string using the ZLIB data format.",
        examples: &[
        ],
        php_manual: Some("https://www.php.net/manual/en/function.gzcompress.php"),
        deprecation: None,
        extension: false,
        internal: false,
        requirements: &[],
    },
    BuiltinContract {
        id: BuiltinId::from_canonical_name("gzdecode"),
        name: "gzdecode",
        area: Area::String,
        module: PhpModule::Zlib,
        since: None,
        kind: BuiltinKind::Function,
        params: &[
            ParamSpec {
                name: "data",
                ty: TypeSpec::Str,
                default: None,
                by_ref: false,
            },
            ParamSpec {
                name: "max_length",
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
        returns: TypeSpec::Union(&[TypeSpec::Str, TypeSpec::False]),
        by_ref_return: false,
        summary: "Decode a gzip-compressed string.",
        examples: &[
        ],
        php_manual: Some("https://www.php.net/manual/en/function.gzdecode.php"),
        deprecation: None,
        extension: false,
        internal: false,
        requirements: &[],
    },
    BuiltinContract {
        id: BuiltinId::from_canonical_name("gzdeflate"),
        name: "gzdeflate",
        area: Area::String,
        module: PhpModule::Zlib,
        since: None,
        kind: BuiltinKind::Function,
        params: &[
            ParamSpec {
                name: "data",
                ty: TypeSpec::Str,
                default: None,
                by_ref: false,
            },
            ParamSpec {
                name: "level",
                ty: TypeSpec::Int,
                default: Some(DefaultSpec::Int(-1)),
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
        summary: "Deflate a string using the DEFLATE data format.",
        examples: &[
        ],
        php_manual: Some("https://www.php.net/manual/en/function.gzdeflate.php"),
        deprecation: None,
        extension: false,
        internal: false,
        requirements: &[],
    },
    BuiltinContract {
        id: BuiltinId::from_canonical_name("gzinflate"),
        name: "gzinflate",
        area: Area::String,
        module: PhpModule::Zlib,
        since: None,
        kind: BuiltinKind::Function,
        params: &[
            ParamSpec {
                name: "data",
                ty: TypeSpec::Str,
                default: None,
                by_ref: false,
            },
            ParamSpec {
                name: "max_length",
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
        summary: "Inflate a deflated string.",
        examples: &[
        ],
        php_manual: Some("https://www.php.net/manual/en/function.gzinflate.php"),
        deprecation: None,
        extension: false,
        internal: false,
        requirements: &[],
    },
    BuiltinContract {
        id: BuiltinId::from_canonical_name("gzuncompress"),
        name: "gzuncompress",
        area: Area::String,
        module: PhpModule::Zlib,
        since: None,
        kind: BuiltinKind::Function,
        params: &[
            ParamSpec {
                name: "data",
                ty: TypeSpec::Str,
                default: None,
                by_ref: false,
            },
            ParamSpec {
                name: "max_length",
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
        summary: "Uncompress a compressed string.",
        examples: &[
        ],
        php_manual: Some("https://www.php.net/manual/en/function.gzuncompress.php"),
        deprecation: None,
        extension: false,
        internal: false,
        requirements: &[],
    },
];
