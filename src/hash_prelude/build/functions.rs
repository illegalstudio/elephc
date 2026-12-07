//! Purpose:
//! The PHP-visible functions of the hash prelude: incremental hashing, HMAC over
//! files, key derivation, `md5_file` / `sha1_file`, and the deprecated `mhash*` family.
//!
//! Called from:
//! - `crate::hash_prelude::build::hash_declarations`.
//!
//! Key details:
//! - TRANSCRIBED from the PHP form kept in `crate::hash_prelude::fragments`; the oracle
//!   test compares both node by node.
//! - Each function mirrors its `PHP_FUNCTION` in php-src: the order of argument checks,
//!   warnings and return values is php-src's.
//! - Signatures must match the shared builtin catalog;
//!   `crate::builtins::parity_tests` compares names, types and defaults.

use crate::parser::ast::*;
use crate::synthetic_class::*;

/// Builds PHP's `hash_init`, transcribed from the PHP form.
pub(super) fn decl_fn_hash_init() -> Stmt {
    function("hash_init")
        .param("algo", TypeExpr::Str)
        .param_default("flags", TypeExpr::Int, e_int(0))
        .param_default("key", TypeExpr::Str, e_str(""))
        .param_default("options", t_array(), e_array(vec![]))
        .returns(t_class("HashContext"))
        .body(vec![
            s_assign("_kind", e_call("elephc_crypto_algo_kind", vec![e_var("algo"), e_call("strlen", vec![e_var("algo")])])),
            s_if(
                e_binop(e_var("_kind"), BinOp::Lt, e_int(0)),
                vec![
                    s_throw(e_new("ValueError", vec![e_str("hash_init(): Argument #1 ($algo) must be a valid hashing algorithm")])),
                ],
                vec![],
                None,
            ),
            s_assign("_name", e_call("strtolower", vec![e_var("algo")])),
            s_if(
                e_binop(e_binop(e_var("flags"), BinOp::BitAnd, e_int(1)), BinOp::StrictNotEq, e_int(0)),
                vec![
                    s_if(
                        e_binop(e_var("_kind"), BinOp::StrictEq, e_int(0)),
                        vec![
                            s_throw(e_new("ValueError", vec![e_str("hash_init(): Argument #1 ($algo) must be a cryptographic hashing algorithm if HMAC is requested")])),
                        ],
                        vec![],
                        None,
                    ),
                    s_if(
                        e_binop(e_var("key"), BinOp::StrictEq, e_str("")),
                        vec![
                            s_throw(e_new("ValueError", vec![e_str("hash_init(): Argument #3 ($key) must not be empty when HMAC is requested")])),
                        ],
                        vec![],
                        None,
                    ),
                    s_return(e_static_call("HashContext", "__elephc_wrap", vec![e_var("_name"), e_call("__elephc_hash_ctx_init", vec![e_binop(e_binop(e_var("_name"), BinOp::Concat, e_str("\0K")), BinOp::Concat, e_var("key"))])])),
                ],
                vec![],
                None,
            ),
            s_assign("_spec", e_call("__elephc_hash_spec", vec![e_str("hash_init"), e_var("_name"), e_var("options")])),
            s_return(e_static_call("HashContext", "__elephc_wrap", vec![e_var("_name"), e_call("__elephc_hash_ctx_init", vec![e_var("_spec")])])),
        ])
        .build()
}

/// Builds PHP's `hash_update`, transcribed from the PHP form.
pub(super) fn decl_fn_hash_update() -> Stmt {
    function("hash_update")
        .param("context", t_class("HashContext"))
        .param("data", TypeExpr::Str)
        .returns(TypeExpr::Bool)
        .body(vec![
            s_assign("raw", e_prop(e_var("context"), "__elephc_ctx")),
            s_return(e_call("__elephc_hash_ctx_update", vec![e_var("raw"), e_var("data")])),
        ])
        .build()
}

/// Builds PHP's `hash_update_file`, transcribed from the PHP form.
pub(super) fn decl_fn_hash_update_file() -> Stmt {
    function("hash_update_file")
        .param("context", t_class("HashContext"))
        .param("filename", TypeExpr::Str)
        .param_untyped_default("stream_context", e_null())
        .returns(TypeExpr::Bool)
        .body(vec![
            s_expr(e_call("__elephc_hash_path", vec![e_str("hash_update_file"), e_int(2), e_var("filename")])),
            s_if(
                e_binop(e_binop(e_var("stream_context"), BinOp::StrictNotEq, e_null()), BinOp::And, e_binop(e_call("__elephc_hash_type_name", vec![e_var("stream_context")]), BinOp::StrictNotEq, e_str("resource"))),
                vec![
                    s_throw(e_new("TypeError", vec![e_binop(e_binop(e_str("hash_update_file(): Argument #3 ($stream_context) must be of type resource or null, "), BinOp::Concat, e_call("__elephc_hash_type_name", vec![e_var("stream_context")])), BinOp::Concat, e_str(" given"))])),
                ],
                vec![],
                None,
            ),
            s_expr(e_call("__elephc_hash_live", vec![e_str("hash_update_file"), e_var("context")])),
            s_assign("_refused", e_binop(e_binop(e_var("stream_context"), BinOp::StrictNotEq, e_null()), BinOp::And, e_binop(e_call("get_resource_type", vec![e_var("stream_context")]), BinOp::StrictNotEq, e_str("stream-context")))),
            s_if(
                e_var("_refused"),
                vec![
                    s_expr(e_call("set_error_handler", vec![e_null()])),
                    s_try(vec![
                        s_assign("_stream", e_error_suppress(e_call("__elephc_hash_open", vec![e_str("hash_update_file"), e_var("filename"), e_null()]))),
                    ], vec![
                    ], Some(vec![
                        s_expr(e_call("restore_error_handler", vec![])),
                    ])),
                ],
                vec![],
                Some(vec![
                s_assign("_stream", e_call("__elephc_hash_open", vec![e_str("hash_update_file"), e_var("filename"), e_var("stream_context")])),
            ]),
            ),
            s_assign("_raw", e_prop(e_var("context"), "__elephc_ctx")),
            s_assign("_fed", e_bool(false)),
            s_if(
                e_binop(e_var("_stream"), BinOp::StrictEq, e_bool(true)),
                vec![
                    s_if(
                        e_var("_refused"),
                        vec![
                            s_expr(e_call("__elephc_hash_read_failed_throwing", vec![e_str("hash_update_file")])),
                        ],
                        vec![],
                        Some(vec![
                        s_expr(e_call("__elephc_hash_read_failed", vec![e_str("hash_update_file")])),
                    ]),
                    ),
                ],
                vec![
                (e_binop(e_var("_stream"), BinOp::StrictNotEq, e_bool(false)), vec![
                    s_expr(e_call("__elephc_hash_feed", vec![e_var("_raw"), e_var("_stream"), e_neg(e_int(1))])),
                    s_expr(e_call("fclose", vec![e_var("_stream")])),
                    s_assign("_fed", e_bool(true)),
                ]),
            ],
                None,
            ),
            s_if(
                e_var("_refused"),
                vec![
                    s_throw(e_new("TypeError", vec![e_str("hash_update_file(): supplied resource is not a valid Stream-Context resource")])),
                ],
                vec![],
                None,
            ),
            s_return(e_var("_fed")),
        ])
        .build()
}

/// Builds PHP's `hash_update_stream`, transcribed from the PHP form.
pub(super) fn decl_fn_hash_update_stream() -> Stmt {
    function("hash_update_stream")
        .param("context", t_class("HashContext"))
        .param_untyped("stream")
        .param_default("length", TypeExpr::Int, e_neg(e_int(1)))
        .returns(TypeExpr::Int)
        .body(vec![
            s_if(
                e_binop(e_call("__elephc_hash_type_name", vec![e_var("stream")]), BinOp::StrictNotEq, e_str("resource")),
                vec![
                    s_throw(e_new("TypeError", vec![e_binop(e_binop(e_str("hash_update_stream(): Argument #2 ($stream) must be of type resource, "), BinOp::Concat, e_call("__elephc_hash_type_name", vec![e_var("stream")])), BinOp::Concat, e_str(" given"))])),
                ],
                vec![],
                None,
            ),
            s_assign("_is_stream", e_binop(e_call("get_resource_type", vec![e_var("stream")]), BinOp::StrictEq, e_str("stream"))),
            s_if(
                e_binop(e_binop(e_const("PHP_VERSION_ID"), BinOp::GtEq, e_int(80500)), BinOp::And, e_not(e_var("_is_stream"))),
                vec![
                    s_throw(e_new("TypeError", vec![e_str("hash_update_stream(): Argument #2 ($stream) must be an open stream resource")])),
                ],
                vec![],
                None,
            ),
            s_expr(e_call("__elephc_hash_live", vec![e_str("hash_update_stream"), e_var("context")])),
            s_if(
                e_not(e_var("_is_stream")),
                vec![
                    s_throw(e_new("TypeError", vec![e_str("hash_update_stream(): supplied resource is not a valid stream resource")])),
                ],
                vec![],
                None,
            ),
            s_assign("_raw", e_prop(e_var("context"), "__elephc_ctx")),
            s_return(e_call("__elephc_hash_feed", vec![e_var("_raw"), e_var("stream"), e_var("length")])),
        ])
        .build()
}

/// Builds PHP's `hash_final`, transcribed from the PHP form.
pub(super) fn decl_fn_hash_final() -> Stmt {
    function("hash_final")
        .param("context", t_class("HashContext"))
        .param_default("binary", TypeExpr::Bool, e_bool(false))
        .returns(TypeExpr::Str)
        .body(vec![
            s_assign("raw", e_prop(e_var("context"), "__elephc_ctx")),
            s_assign("_digest", e_call("__elephc_hash_ctx_final", vec![e_var("raw"), e_var("binary")])),
            s_prop_assign(e_var("context"), "__elephc_finalized", e_bool(true)),
            s_return(e_var("_digest")),
        ])
        .build()
}

/// Builds PHP's `hash_copy`, transcribed from the PHP form.
pub(super) fn decl_fn_hash_copy() -> Stmt {
    function("hash_copy")
        .param("context", t_class("HashContext"))
        .returns(t_class("HashContext"))
        .body(vec![
            s_assign("raw", e_prop(e_var("context"), "__elephc_ctx")),
            s_return(e_static_call("HashContext", "__elephc_wrap", vec![e_prop(e_var("context"), "algo"), e_call("__elephc_hash_ctx_copy", vec![e_var("raw")])])),
        ])
        .build()
}

/// Builds PHP's `hash_hmac_algos`, transcribed from the PHP form.
pub(super) fn decl_fn_hash_hmac_algos() -> Stmt {
    function("hash_hmac_algos")
        .returns(t_array())
        .body(vec![
            s_assign("_names", e_array(vec![])),
            s_assign("_index", e_int(0)),
            s_assign("_length", e_call("elephc_crypto_algo_name", vec![e_var("_index")])),
            s_while(e_binop(e_var("_length"), BinOp::GtEq, e_int(0)), vec![
                s_assign("_name", e_call("__elephc_hash_out", vec![e_var("_length")])),
                s_if(
                    e_binop(e_call("elephc_crypto_algo_kind", vec![e_var("_name"), e_call("strlen", vec![e_var("_name")])]), BinOp::StrictEq, e_int(1)),
                    vec![
                        s_array_push("_names", e_var("_name")),
                    ],
                    vec![],
                    None,
                ),
                s_expr(e_post_inc("_index")),
                s_assign("_length", e_call("elephc_crypto_algo_name", vec![e_var("_index")])),
            ]),
            s_return(e_var("_names")),
        ])
        .build()
}

/// Builds PHP's `hash_hmac_file`, transcribed from the PHP form.
pub(super) fn decl_fn_hash_hmac_file() -> Stmt {
    function("hash_hmac_file")
        .param("algo", TypeExpr::Str)
        .param("filename", TypeExpr::Str)
        .param("key", TypeExpr::Str)
        .param_default("binary", TypeExpr::Bool, e_bool(false))
        .returns(t_union(vec![TypeExpr::Str, TypeExpr::False]))
        .body(vec![
            s_assign("_name", e_call("__elephc_hash_algo", vec![e_str("hash_hmac_file"), e_var("algo"), e_bool(true)])),
            s_expr(e_call("__elephc_hash_path", vec![e_str("hash_hmac_file"), e_int(2), e_var("filename")])),
            s_assign("_stream", e_call("__elephc_hash_open", vec![e_str("hash_hmac_file"), e_var("filename"), e_null()])),
            s_if(
                e_binop(e_var("_stream"), BinOp::StrictEq, e_bool(false)),
                vec![
                    s_return(e_bool(false)),
                ],
                vec![],
                None,
            ),
            s_if(
                e_binop(e_var("_stream"), BinOp::StrictEq, e_bool(true)),
                vec![
                    s_expr(e_call("__elephc_hash_read_failed", vec![e_str("hash_hmac_file")])),
                    s_return(e_bool(false)),
                ],
                vec![],
                None,
            ),
            s_return(e_call("__elephc_hash_stream_digest", vec![e_binop(e_binop(e_var("_name"), BinOp::Concat, e_str("\0K")), BinOp::Concat, e_var("key")), e_var("_stream"), e_var("binary")])),
        ])
        .build()
}

/// Builds PHP's `hash_pbkdf2`, transcribed from the PHP form.
pub(super) fn decl_fn_hash_pbkdf2() -> Stmt {
    function("hash_pbkdf2")
        .param("algo", TypeExpr::Str)
        .param("password", TypeExpr::Str)
        .param("salt", TypeExpr::Str)
        .param("iterations", TypeExpr::Int)
        .param_default("length", TypeExpr::Int, e_int(0))
        .param_default("binary", TypeExpr::Bool, e_bool(false))
        .param_default("options", t_array(), e_array(vec![]))
        .returns(TypeExpr::Str)
        .body(vec![
            s_assign("_name", e_call("__elephc_hash_algo", vec![e_str("hash_pbkdf2"), e_var("algo"), e_bool(true)])),
            s_if(
                e_binop(e_var("iterations"), BinOp::LtEq, e_int(0)),
                vec![
                    s_throw(e_new("ValueError", vec![e_str("hash_pbkdf2(): Argument #4 ($iterations) must be greater than 0")])),
                ],
                vec![],
                None,
            ),
            s_if(
                e_binop(e_var("length"), BinOp::Lt, e_int(0)),
                vec![
                    s_throw(e_new("ValueError", vec![e_str("hash_pbkdf2(): Argument #5 ($length) must be greater than or equal to 0")])),
                ],
                vec![],
                None,
            ),
            s_expr(e_call("elephc_crypto_operand", vec![e_int(0), e_var("password"), e_call("strlen", vec![e_var("password")])])),
            s_expr(e_call("elephc_crypto_operand", vec![e_int(1), e_var("salt"), e_call("strlen", vec![e_var("salt")])])),
            s_assign("_length", e_call("elephc_crypto_pbkdf2", vec![e_var("_name"), e_call("strlen", vec![e_var("_name")]), e_var("iterations"), e_var("length"), e_ternary(e_var("binary"), e_int(1), e_int(0))])),
            s_if(
                e_binop(e_var("_length"), BinOp::Lt, e_int(0)),
                vec![
                    s_throw(e_new("ValueError", vec![e_str("hash_pbkdf2(): Argument #5 ($length) is too large")])),
                ],
                vec![],
                None,
            ),
            s_return(e_call("__elephc_hash_out", vec![e_var("_length")])),
        ])
        .build()
}

/// Builds PHP's `hash_hkdf`, transcribed from the PHP form.
pub(super) fn decl_fn_hash_hkdf() -> Stmt {
    function("hash_hkdf")
        .param("algo", TypeExpr::Str)
        .param("key", TypeExpr::Str)
        .param_default("length", TypeExpr::Int, e_int(0))
        .param_default("info", TypeExpr::Str, e_str(""))
        .param_default("salt", TypeExpr::Str, e_str(""))
        .returns(TypeExpr::Str)
        .body(vec![
            s_assign("_name", e_call("__elephc_hash_algo", vec![e_str("hash_hkdf"), e_var("algo"), e_bool(true)])),
            s_if(
                e_binop(e_var("key"), BinOp::StrictEq, e_str("")),
                vec![
                    s_throw(e_new("ValueError", vec![e_str("hash_hkdf(): Argument #2 ($key) must not be empty")])),
                ],
                vec![],
                None,
            ),
            s_if(
                e_binop(e_var("length"), BinOp::Lt, e_int(0)),
                vec![
                    s_throw(e_new("ValueError", vec![e_str("hash_hkdf(): Argument #3 ($length) must be greater than or equal to 0")])),
                ],
                vec![],
                None,
            ),
            s_assign("_limit", e_binop(e_call("elephc_crypto_algo_size", vec![e_var("_name"), e_call("strlen", vec![e_var("_name")])]), BinOp::Mul, e_int(255))),
            s_if(
                e_binop(e_var("length"), BinOp::Gt, e_var("_limit")),
                vec![
                    s_throw(e_new("ValueError", vec![e_binop(e_str("hash_hkdf(): Argument #3 ($length) must be less than or equal to "), BinOp::Concat, e_var("_limit"))])),
                ],
                vec![],
                None,
            ),
            s_expr(e_call("elephc_crypto_operand", vec![e_int(0), e_var("key"), e_call("strlen", vec![e_var("key")])])),
            s_expr(e_call("elephc_crypto_operand", vec![e_int(1), e_var("info"), e_call("strlen", vec![e_var("info")])])),
            s_expr(e_call("elephc_crypto_operand", vec![e_int(2), e_var("salt"), e_call("strlen", vec![e_var("salt")])])),
            s_return(e_call("__elephc_hash_out", vec![e_call("elephc_crypto_hkdf", vec![e_var("_name"), e_call("strlen", vec![e_var("_name")]), e_var("length")])])),
        ])
        .build()
}

/// Builds PHP's `md5_file`, transcribed from the PHP form.
pub(super) fn decl_fn_md5_file() -> Stmt {
    function("md5_file")
        .param("filename", TypeExpr::Str)
        .param_default("binary", TypeExpr::Bool, e_bool(false))
        .returns(t_union(vec![TypeExpr::Str, TypeExpr::False]))
        .body(vec![
            s_expr(e_call("__elephc_hash_path", vec![e_str("md5_file"), e_int(1), e_var("filename")])),
            s_assign("_stream", e_call("__elephc_hash_open", vec![e_str("md5_file"), e_var("filename"), e_null()])),
            s_if(
                e_binop(e_var("_stream"), BinOp::StrictEq, e_bool(false)),
                vec![
                    s_return(e_bool(false)),
                ],
                vec![],
                None,
            ),
            s_if(
                e_binop(e_var("_stream"), BinOp::StrictEq, e_bool(true)),
                vec![
                    s_expr(e_call("__elephc_hash_read_failed", vec![e_str("md5_file")])),
                    s_assign("_raw", e_call("__elephc_hash_ctx_init", vec![e_str("md5")])),
                    s_return(e_call("__elephc_hash_ctx_final", vec![e_var("_raw"), e_var("binary")])),
                ],
                vec![],
                None,
            ),
            s_return(e_call("__elephc_hash_stream_digest", vec![e_str("md5"), e_var("_stream"), e_var("binary")])),
        ])
        .build()
}

/// Builds PHP's `sha1_file`, transcribed from the PHP form.
pub(super) fn decl_fn_sha1_file() -> Stmt {
    function("sha1_file")
        .param("filename", TypeExpr::Str)
        .param_default("binary", TypeExpr::Bool, e_bool(false))
        .returns(t_union(vec![TypeExpr::Str, TypeExpr::False]))
        .body(vec![
            s_expr(e_call("__elephc_hash_path", vec![e_str("sha1_file"), e_int(1), e_var("filename")])),
            s_assign("_stream", e_call("__elephc_hash_open", vec![e_str("sha1_file"), e_var("filename"), e_null()])),
            s_if(
                e_binop(e_var("_stream"), BinOp::StrictEq, e_bool(false)),
                vec![
                    s_return(e_bool(false)),
                ],
                vec![],
                None,
            ),
            s_if(
                e_binop(e_var("_stream"), BinOp::StrictEq, e_bool(true)),
                vec![
                    s_expr(e_call("__elephc_hash_read_failed", vec![e_str("sha1_file")])),
                    s_return(e_bool(false)),
                ],
                vec![],
                None,
            ),
            s_return(e_call("__elephc_hash_stream_digest", vec![e_str("sha1"), e_var("_stream"), e_var("binary")])),
        ])
        .build()
}

/// Builds PHP's `mhash_count`, transcribed from the PHP form.
pub(super) fn decl_fn_mhash_count() -> Stmt {
    function("mhash_count")
        .returns(TypeExpr::Int)
        .body(vec![
            s_if(
                e_binop(e_const("PHP_VERSION_ID"), BinOp::GtEq, e_int(80100)),
                vec![
                    s_expr(e_call("__elephc_builtin_deprecated", vec![e_ternary(e_binop(e_const("PHP_VERSION_ID"), BinOp::GtEq, e_int(80400)), e_str("Function mhash_count() is deprecated since 8.1"), e_str("Function mhash_count() is deprecated"))])),
                ],
                vec![],
                None,
            ),
            s_return(e_call("elephc_crypto_mhash_count", vec![])),
        ])
        .build()
}

/// Builds PHP's `mhash_get_block_size`, transcribed from the PHP form.
pub(super) fn decl_fn_mhash_get_block_size() -> Stmt {
    function("mhash_get_block_size")
        .param("algo", TypeExpr::Int)
        .returns(t_union(vec![TypeExpr::Int, TypeExpr::False]))
        .body(vec![
            s_if(
                e_binop(e_const("PHP_VERSION_ID"), BinOp::GtEq, e_int(80100)),
                vec![
                    s_expr(e_call("__elephc_builtin_deprecated", vec![e_ternary(e_binop(e_const("PHP_VERSION_ID"), BinOp::GtEq, e_int(80400)), e_str("Function mhash_get_block_size() is deprecated since 8.1"), e_str("Function mhash_get_block_size() is deprecated"))])),
                ],
                vec![],
                None,
            ),
            s_assign("_length", e_call("elephc_crypto_mhash_algo", vec![e_var("algo")])),
            s_if(
                e_binop(e_var("_length"), BinOp::Lt, e_int(0)),
                vec![
                    s_return(e_bool(false)),
                ],
                vec![],
                None,
            ),
            s_assign("_name", e_call("__elephc_hash_out", vec![e_var("_length")])),
            s_return(e_call("elephc_crypto_algo_size", vec![e_var("_name"), e_call("strlen", vec![e_var("_name")])])),
        ])
        .build()
}

/// Builds PHP's `mhash_get_hash_name`, transcribed from the PHP form.
pub(super) fn decl_fn_mhash_get_hash_name() -> Stmt {
    function("mhash_get_hash_name")
        .param("algo", TypeExpr::Int)
        .returns(t_union(vec![TypeExpr::Str, TypeExpr::False]))
        .body(vec![
            s_if(
                e_binop(e_const("PHP_VERSION_ID"), BinOp::GtEq, e_int(80100)),
                vec![
                    s_expr(e_call("__elephc_builtin_deprecated", vec![e_ternary(e_binop(e_const("PHP_VERSION_ID"), BinOp::GtEq, e_int(80400)), e_str("Function mhash_get_hash_name() is deprecated since 8.1"), e_str("Function mhash_get_hash_name() is deprecated"))])),
                ],
                vec![],
                None,
            ),
            s_assign("_length", e_call("elephc_crypto_mhash_name", vec![e_var("algo")])),
            s_if(
                e_binop(e_var("_length"), BinOp::Lt, e_int(0)),
                vec![
                    s_return(e_bool(false)),
                ],
                vec![],
                None,
            ),
            s_return(e_call("__elephc_hash_out", vec![e_var("_length")])),
        ])
        .build()
}

/// Builds PHP's `mhash_keygen_s2k`, transcribed from the PHP form.
pub(super) fn decl_fn_mhash_keygen_s2k() -> Stmt {
    function("mhash_keygen_s2k")
        .param("algo", TypeExpr::Int)
        .param("password", TypeExpr::Str)
        .param("salt", TypeExpr::Str)
        .param("length", TypeExpr::Int)
        .returns(t_union(vec![TypeExpr::Str, TypeExpr::False]))
        .body(vec![
            s_if(
                e_binop(e_const("PHP_VERSION_ID"), BinOp::GtEq, e_int(80100)),
                vec![
                    s_expr(e_call("__elephc_builtin_deprecated", vec![e_ternary(e_binop(e_const("PHP_VERSION_ID"), BinOp::GtEq, e_int(80400)), e_str("Function mhash_keygen_s2k() is deprecated since 8.1"), e_str("Function mhash_keygen_s2k() is deprecated"))])),
                ],
                vec![],
                None,
            ),
            s_assign("_bytes", e_binop(e_binop(e_binop(e_var("length"), BinOp::BitAnd, e_int(4294967295)), BinOp::BitXor, e_int(2147483648)), BinOp::Sub, e_int(2147483648))),
            s_if(
                e_binop(e_var("_bytes"), BinOp::LtEq, e_int(0)),
                vec![
                    s_throw(e_new("ValueError", vec![e_str("mhash_keygen_s2k(): Argument #4 ($length) must be a greater than 0")])),
                ],
                vec![],
                None,
            ),
            s_expr(e_call("elephc_crypto_operand", vec![e_int(0), e_var("password"), e_call("strlen", vec![e_var("password")])])),
            s_expr(e_call("elephc_crypto_operand", vec![e_int(1), e_var("salt"), e_call("strlen", vec![e_var("salt")])])),
            s_assign("_length", e_call("elephc_crypto_mhash_s2k", vec![e_var("algo"), e_var("_bytes")])),
            s_if(
                e_binop(e_var("_length"), BinOp::Lt, e_int(0)),
                vec![
                    s_return(e_bool(false)),
                ],
                vec![],
                None,
            ),
            s_return(e_call("__elephc_hash_out", vec![e_var("_length")])),
        ])
        .build()
}

/// Builds PHP's `mhash`, transcribed from the PHP form.
pub(super) fn decl_fn_mhash() -> Stmt {
    function("mhash")
        .param("algo", TypeExpr::Int)
        .param("data", TypeExpr::Str)
        .param_default("key", t_nullable(TypeExpr::Str), e_null())
        .returns(t_union(vec![TypeExpr::Str, TypeExpr::False]))
        .body(vec![
            s_if(
                e_binop(e_const("PHP_VERSION_ID"), BinOp::GtEq, e_int(80100)),
                vec![
                    s_expr(e_call("__elephc_builtin_deprecated", vec![e_ternary(e_binop(e_const("PHP_VERSION_ID"), BinOp::GtEq, e_int(80400)), e_str("Function mhash() is deprecated since 8.1"), e_str("Function mhash() is deprecated"))])),
                ],
                vec![],
                None,
            ),
            s_assign("_length", e_call("elephc_crypto_mhash_algo", vec![e_var("algo")])),
            s_if(
                e_binop(e_var("_length"), BinOp::Lt, e_int(0)),
                vec![
                    s_return(e_bool(false)),
                ],
                vec![],
                None,
            ),
            s_assign("_name", e_call("__elephc_hash_out", vec![e_var("_length")])),
            s_assign("_spec", e_var("_name")),
            s_if(
                e_binop(e_var("key"), BinOp::StrictNotEq, e_null()),
                vec![
                    s_if(
                        e_binop(e_call("elephc_crypto_algo_kind", vec![e_var("_name"), e_call("strlen", vec![e_var("_name")])]), BinOp::StrictNotEq, e_int(1)),
                        vec![
                            s_throw(e_new("ValueError", vec![e_str("mhash(): Argument #1 ($algo) must be a valid cryptographic hashing algorithm")])),
                        ],
                        vec![],
                        None,
                    ),
                    s_assign("_spec", e_binop(e_binop(e_var("_name"), BinOp::Concat, e_str("\0K")), BinOp::Concat, e_var("key"))),
                ],
                vec![],
                None,
            ),
            s_assign("_raw", e_call("__elephc_hash_ctx_init", vec![e_var("_spec")])),
            s_expr(e_call("__elephc_hash_ctx_update", vec![e_var("_raw"), e_var("data")])),
            s_return(e_call("__elephc_hash_ctx_final", vec![e_var("_raw"), e_bool(true)])),
        ])
        .build()
}
