//! Purpose:
//! Canonical shared builtin contracts of `PhpModule::Standard` in `Area::Callables`.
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
        id: BuiltinId::from_canonical_name("call_user_func"),
        name: "call_user_func",
        area: Area::Callables,
        module: PhpModule::Standard,
        since: None,
        kind: BuiltinKind::Function,
        params: &[
            ParamSpec {
                name: "callback",
                ty: TypeSpec::Mixed,
                default: None,
                by_ref: false,
            },
        ],
        variadic: Some("args"),
        variadic_by_ref: false,
        min_args: None,
        max_args: None,
        arity_error: None,
        returns: TypeSpec::Mixed,
        by_ref_return: false,
        summary: "Calls a callback with the given arguments.",
        examples: &[
        ],
        php_manual: Some("function.call-user-func"),
        deprecation: None,
        extension: false,
        internal: false,
        requirements: &[],
    },
    BuiltinContract {
        id: BuiltinId::from_canonical_name("call_user_func_array"),
        name: "call_user_func_array",
        area: Area::Callables,
        module: PhpModule::Standard,
        since: None,
        kind: BuiltinKind::Function,
        params: &[
            ParamSpec {
                name: "callback",
                ty: TypeSpec::Mixed,
                default: None,
                by_ref: false,
            },
            ParamSpec {
                name: "args",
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
        summary: "Calls a callback with an array of parameters.",
        examples: &[
        ],
        php_manual: Some("function.call-user-func-array"),
        deprecation: None,
        extension: false,
        internal: false,
        requirements: &[],
    },
    BuiltinContract {
        id: BuiltinId::from_canonical_name("forward_static_call"),
        name: "forward_static_call",
        area: Area::Callables,
        module: PhpModule::Standard,
        since: None,
        kind: BuiltinKind::Function,
        params: &[
            ParamSpec {
                name: "callback",
                ty: TypeSpec::Mixed,
                default: None,
                by_ref: false,
            },
        ],
        variadic: Some("args"),
        variadic_by_ref: false,
        min_args: None,
        max_args: None,
        arity_error: None,
        returns: TypeSpec::Mixed,
        by_ref_return: false,
        summary: "Calls a static method with the given arguments, forwarding the calling class.",
        examples: &[
        ],
        php_manual: Some("function.forward-static-call"),
        deprecation: None,
        extension: false,
        internal: false,
        requirements: &[],
    },
    BuiltinContract {
        id: BuiltinId::from_canonical_name("forward_static_call_array"),
        name: "forward_static_call_array",
        area: Area::Callables,
        module: PhpModule::Standard,
        since: None,
        kind: BuiltinKind::Function,
        params: &[
            ParamSpec {
                name: "callback",
                ty: TypeSpec::Mixed,
                default: None,
                by_ref: false,
            },
            ParamSpec {
                name: "args",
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
        summary: "Calls a static method with an array of parameters, forwarding the calling class.",
        examples: &[
        ],
        php_manual: Some("function.forward-static-call-array"),
        deprecation: None,
        extension: false,
        internal: false,
        requirements: &[],
    },
];
