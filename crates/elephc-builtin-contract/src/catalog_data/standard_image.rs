//! Purpose:
//! Canonical shared builtin contracts of `PhpModule::Standard` in `Area::Image`.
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
        id: BuiltinId::from_canonical_name("getimagesize"),
        name: "getimagesize",
        area: Area::Image,
        module: PhpModule::Standard,
        since: None,
        kind: BuiltinKind::PreludeProvided,
        params: &[
            ParamSpec {
                name: "filename",
                ty: TypeSpec::Str,
                default: None,
                by_ref: false,
            },
            ParamSpec {
                name: "image_info",
                ty: TypeSpec::Mixed,
                default: Some(DefaultSpec::Null),
                by_ref: true,
            },
        ],
        variadic: None,
        variadic_by_ref: false,
        min_args: None,
        max_args: None,
        arity_error: None,
        returns: TypeSpec::Mixed,
        by_ref_return: false,
        summary: "Returns an image file's size, type, and MIME type.",
        examples: &[
        ],
        php_manual: Some("https://www.php.net/manual/en/function.getimagesize.php"),
        deprecation: None,
        extension: false,
        internal: false,
        requirements: &[],
    },
    BuiltinContract {
        id: BuiltinId::from_canonical_name("getimagesizefromstring"),
        name: "getimagesizefromstring",
        area: Area::Image,
        module: PhpModule::Standard,
        since: None,
        kind: BuiltinKind::PreludeProvided,
        params: &[
            ParamSpec {
                name: "data",
                ty: TypeSpec::Str,
                default: None,
                by_ref: false,
            },
            ParamSpec {
                name: "image_info",
                ty: TypeSpec::Mixed,
                default: Some(DefaultSpec::Null),
                by_ref: true,
            },
        ],
        variadic: None,
        variadic_by_ref: false,
        min_args: None,
        max_args: None,
        arity_error: None,
        returns: TypeSpec::Mixed,
        by_ref_return: false,
        summary: "Returns the size, type, and MIME type of an image held in a string.",
        examples: &[
        ],
        php_manual: Some("https://www.php.net/manual/en/function.getimagesizefromstring.php"),
        deprecation: None,
        extension: false,
        internal: false,
        requirements: &[],
    },
    BuiltinContract {
        id: BuiltinId::from_canonical_name("image_type_to_extension"),
        name: "image_type_to_extension",
        area: Area::Image,
        module: PhpModule::Standard,
        since: None,
        kind: BuiltinKind::PreludeProvided,
        params: &[
            ParamSpec {
                name: "image_type",
                ty: TypeSpec::Int,
                default: None,
                by_ref: false,
            },
            ParamSpec {
                name: "include_dot",
                ty: TypeSpec::Bool,
                default: Some(DefaultSpec::Bool(true)),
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
        summary: "Returns the filename extension for an IMAGETYPE_* constant.",
        examples: &[
        ],
        php_manual: Some("https://www.php.net/manual/en/function.image-type-to-extension.php"),
        deprecation: None,
        extension: false,
        internal: false,
        requirements: &[],
    },
    BuiltinContract {
        id: BuiltinId::from_canonical_name("image_type_to_mime_type"),
        name: "image_type_to_mime_type",
        area: Area::Image,
        module: PhpModule::Standard,
        since: None,
        kind: BuiltinKind::PreludeProvided,
        params: &[
            ParamSpec {
                name: "image_type",
                ty: TypeSpec::Int,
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
        summary: "Returns the MIME type for an IMAGETYPE_* constant.",
        examples: &[
        ],
        php_manual: Some("https://www.php.net/manual/en/function.image-type-to-mime-type.php"),
        deprecation: None,
        extension: false,
        internal: false,
        requirements: &[],
    },
    BuiltinContract {
        id: BuiltinId::from_canonical_name("iptcembed"),
        name: "iptcembed",
        area: Area::Image,
        module: PhpModule::Standard,
        since: None,
        kind: BuiltinKind::PreludeProvided,
        params: &[
            ParamSpec {
                name: "iptcdata",
                ty: TypeSpec::Str,
                default: None,
                by_ref: false,
            },
            ParamSpec {
                name: "jpeg_file_name",
                ty: TypeSpec::Str,
                default: None,
                by_ref: false,
            },
            ParamSpec {
                name: "spool",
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
        summary: "Embeds an IPTC block into a JPEG file.",
        examples: &[
        ],
        php_manual: Some("https://www.php.net/manual/en/function.iptcembed.php"),
        deprecation: None,
        extension: false,
        internal: false,
        requirements: &[],
    },
    BuiltinContract {
        id: BuiltinId::from_canonical_name("iptcparse"),
        name: "iptcparse",
        area: Area::Image,
        module: PhpModule::Standard,
        since: None,
        kind: BuiltinKind::PreludeProvided,
        params: &[
            ParamSpec {
                name: "iptcblock",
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
        summary: "Parses an IPTC block into its tag arrays.",
        examples: &[
        ],
        php_manual: Some("https://www.php.net/manual/en/function.iptcparse.php"),
        deprecation: None,
        extension: false,
        internal: false,
        requirements: &[],
    },
];
