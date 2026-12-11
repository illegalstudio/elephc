//! Purpose:
//! Canonical shared builtin contracts of `PhpModule::Exif`.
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
        id: BuiltinId::from_canonical_name("exif_imagetype"),
        name: "exif_imagetype",
        area: Area::Image,
        module: PhpModule::Exif,
        since: None,
        kind: BuiltinKind::PreludeProvided,
        params: &[
            ParamSpec {
                name: "filename",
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
        summary: "Identifies an image file's type, or false when it is not an image.",
        examples: &[
        ],
        php_manual: Some("https://www.php.net/manual/en/function.exif-imagetype.php"),
        deprecation: None,
        extension: false,
        internal: false,
        requirements: &[],
    },
    BuiltinContract {
        id: BuiltinId::from_canonical_name("exif_read_data"),
        name: "exif_read_data",
        area: Area::Image,
        module: PhpModule::Exif,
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
                name: "required_sections",
                ty: TypeSpec::Nullable(&TypeSpec::Str),
                default: Some(DefaultSpec::Null),
                by_ref: false,
            },
            ParamSpec {
                name: "as_arrays",
                ty: TypeSpec::Bool,
                default: Some(DefaultSpec::Bool(false)),
                by_ref: false,
            },
            ParamSpec {
                name: "read_thumbnail",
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
        summary: "Reads the EXIF headers of a JPEG or TIFF image.",
        examples: &[
        ],
        php_manual: Some("https://www.php.net/manual/en/function.exif-read-data.php"),
        deprecation: None,
        extension: false,
        internal: false,
        requirements: &[],
    },
    BuiltinContract {
        id: BuiltinId::from_canonical_name("exif_tagname"),
        name: "exif_tagname",
        area: Area::Image,
        module: PhpModule::Exif,
        since: None,
        kind: BuiltinKind::PreludeProvided,
        params: &[
            ParamSpec {
                name: "index",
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
        returns: TypeSpec::Mixed,
        by_ref_return: false,
        summary: "Returns the name of an EXIF tag index.",
        examples: &[
        ],
        php_manual: Some("https://www.php.net/manual/en/function.exif-tagname.php"),
        deprecation: None,
        extension: false,
        internal: false,
        requirements: &[],
    },
    BuiltinContract {
        id: BuiltinId::from_canonical_name("exif_thumbnail"),
        name: "exif_thumbnail",
        area: Area::Image,
        module: PhpModule::Exif,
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
                name: "width",
                ty: TypeSpec::Mixed,
                default: Some(DefaultSpec::Int(0)),
                by_ref: true,
            },
            ParamSpec {
                name: "height",
                ty: TypeSpec::Mixed,
                default: Some(DefaultSpec::Int(0)),
                by_ref: true,
            },
            ParamSpec {
                name: "image_type",
                ty: TypeSpec::Mixed,
                default: Some(DefaultSpec::Int(0)),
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
        summary: "Returns the embedded thumbnail of an image, with its size and type.",
        examples: &[
        ],
        php_manual: Some("https://www.php.net/manual/en/function.exif-thumbnail.php"),
        deprecation: None,
        extension: false,
        internal: false,
        requirements: &[],
    },
    BuiltinContract {
        id: BuiltinId::from_canonical_name("read_exif_data"),
        name: "read_exif_data",
        area: Area::Image,
        module: PhpModule::Exif,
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
                name: "required_sections",
                ty: TypeSpec::Nullable(&TypeSpec::Str),
                default: Some(DefaultSpec::Null),
                by_ref: false,
            },
            ParamSpec {
                name: "as_arrays",
                ty: TypeSpec::Bool,
                default: Some(DefaultSpec::Bool(false)),
                by_ref: false,
            },
            ParamSpec {
                name: "read_thumbnail",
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
        summary: "Alias of exif_read_data().",
        examples: &[
        ],
        php_manual: None,
        deprecation: None,
        extension: true,
        internal: false,
        requirements: &[],
    },
];
