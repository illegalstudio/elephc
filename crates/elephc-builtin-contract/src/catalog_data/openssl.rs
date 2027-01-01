//! Purpose:
//! Canonical shared builtin contracts of `PhpModule::Openssl`.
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
        id: BuiltinId::from_canonical_name("openssl_cipher_iv_length"),
        name: "openssl_cipher_iv_length",
        area: Area::String,
        module: PhpModule::Openssl,
        since: None,
        kind: BuiltinKind::Function,
        params: &[
            ParamSpec {
                name: "cipher_algo",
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
        summary: "Returns the IV length for a supported cipher.",
        examples: &[
        ],
        php_manual: Some("https://www.php.net/manual/en/function.openssl-cipher-iv-length.php"),
        deprecation: None,
        extension: false,
        internal: false,
        requirements: &[],
    },
    BuiltinContract {
        id: BuiltinId::from_canonical_name("openssl_decrypt"),
        name: "openssl_decrypt",
        area: Area::String,
        module: PhpModule::Openssl,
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
                name: "cipher_algo",
                ty: TypeSpec::Str,
                default: None,
                by_ref: false,
            },
            ParamSpec {
                name: "passphrase",
                ty: TypeSpec::Str,
                default: None,
                by_ref: false,
            },
            ParamSpec {
                name: "options",
                ty: TypeSpec::Int,
                default: Some(DefaultSpec::Int(0)),
                by_ref: false,
            },
            ParamSpec {
                name: "iv",
                ty: TypeSpec::Str,
                default: Some(DefaultSpec::Str("")),
                by_ref: false,
            },
            ParamSpec {
                name: "tag",
                ty: TypeSpec::Mixed,
                default: Some(DefaultSpec::Null),
                by_ref: false,
            },
            ParamSpec {
                name: "aad",
                ty: TypeSpec::Str,
                default: Some(DefaultSpec::Str("")),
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
        summary: "Decrypts data with a cipher from the OpenSSL 3.6.4 default-provider catalog.",
        examples: &[
        ],
        php_manual: Some("https://www.php.net/manual/en/function.openssl-decrypt.php"),
        deprecation: None,
        extension: false,
        internal: false,
        requirements: &[],
    },
    BuiltinContract {
        id: BuiltinId::from_canonical_name("openssl_encrypt"),
        name: "openssl_encrypt",
        area: Area::String,
        module: PhpModule::Openssl,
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
                name: "cipher_algo",
                ty: TypeSpec::Str,
                default: None,
                by_ref: false,
            },
            ParamSpec {
                name: "passphrase",
                ty: TypeSpec::Str,
                default: None,
                by_ref: false,
            },
            ParamSpec {
                name: "options",
                ty: TypeSpec::Int,
                default: Some(DefaultSpec::Int(0)),
                by_ref: false,
            },
            ParamSpec {
                name: "iv",
                ty: TypeSpec::Str,
                default: Some(DefaultSpec::Str("")),
                by_ref: false,
            },
            ParamSpec {
                name: "tag",
                ty: TypeSpec::Mixed,
                default: Some(DefaultSpec::Null),
                by_ref: true,
            },
            ParamSpec {
                name: "aad",
                ty: TypeSpec::Str,
                default: Some(DefaultSpec::Str("")),
                by_ref: false,
            },
            ParamSpec {
                name: "tag_length",
                ty: TypeSpec::Int,
                default: Some(DefaultSpec::Int(16)),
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
        summary: "Encrypts data with a cipher from the OpenSSL 3.6.4 default-provider catalog.",
        examples: &[
        ],
        php_manual: Some("https://www.php.net/manual/en/function.openssl-encrypt.php"),
        deprecation: None,
        extension: false,
        internal: false,
        requirements: &[],
    },
    BuiltinContract {
        id: BuiltinId::from_canonical_name("openssl_get_cipher_methods"),
        name: "openssl_get_cipher_methods",
        area: Area::String,
        module: PhpModule::Openssl,
        since: None,
        kind: BuiltinKind::Function,
        params: &[
            ParamSpec {
                name: "aliases",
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
        summary: "Returns PHP's OpenSSL 3.6.4 default-provider cipher method names.",
        examples: &[
        ],
        php_manual: Some("https://www.php.net/manual/en/function.openssl-get-cipher-methods.php"),
        deprecation: None,
        extension: false,
        internal: false,
        requirements: &[],
    },
];
