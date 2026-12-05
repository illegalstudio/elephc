//! Purpose:
//! Internal helpers of the hash prelude: the bridge output buffer, algorithm
//! validation, context specs with the `seed` / `secret` options, file opening and
//! stream feeding, and the helpers behind the `$options` form of `hash()` and
//! `hash_file()`.
//!
//! Called from:
//! - The functions built in `crate::hash_prelude::build::functions`, and the name
//!   resolver's rewrite of `hash()` / `hash_file()` calls that pass `$options`; the
//!   helpers are reached as ordinary PHP function calls in the built AST.
//!
//! Key details:
//! - TRANSCRIBED from the PHP form kept in `crate::hash_prelude::fragments`; the oracle
//!   test compares both node by node.
//! - Local variables are `$_`-prefixed so function locals cannot collide with user
//!   globals in the checker's name-keyed analyses. Parameter names stay as written.
//! - The bridge output buffer is shared by every call on the thread, so a helper copies
//!   a result out with `__elephc_hash_out` before it calls the bridge again.

use crate::parser::ast::*;
use crate::synthetic_class::*;

/// Builds the internal helper `__elephc_hash_out`, transcribed from the PHP form.
pub(super) fn decl_fn_elephc_hash_out() -> Stmt {
    function("__elephc_hash_out")
        .param("length", TypeExpr::Int)
        .returns(TypeExpr::Str)
        .body(vec![
            s_if(
                e_binop(e_var("length"), BinOp::LtEq, e_int(0)),
                vec![
                    s_return(e_str("")),
                ],
                vec![],
                None,
            ),
            s_return(e_call("__elephc_ptr_read_string", vec![e_call("elephc_crypto_out_ptr", vec![]), e_var("length")])),
        ])
        .build()
}

/// Builds the internal helper `__elephc_hash_type_name`, transcribed from the PHP form.
pub(super) fn decl_fn_elephc_hash_type_name() -> Stmt {
    function("__elephc_hash_type_name")
        .param("value", t_mixed())
        .returns(TypeExpr::Str)
        .body(vec![
            s_if(
                e_call("is_null", vec![e_var("value")]),
                vec![
                    s_return(e_str("null")),
                ],
                vec![],
                None,
            ),
            s_if(
                e_call("is_bool", vec![e_var("value")]),
                vec![
                    s_if(
                        e_binop(e_const("PHP_VERSION_ID"), BinOp::GtEq, e_int(80300)),
                        vec![
                            s_return(e_ternary(e_var("value"), e_str("true"), e_str("false"))),
                        ],
                        vec![],
                        None,
                    ),
                    s_return(e_str("bool")),
                ],
                vec![],
                None,
            ),
            s_if(
                e_call("is_object", vec![e_var("value")]),
                vec![
                    s_return(e_call("get_class", vec![e_var("value")])),
                ],
                vec![],
                None,
            ),
            s_if(
                e_call("is_int", vec![e_var("value")]),
                vec![
                    s_return(e_str("int")),
                ],
                vec![],
                None,
            ),
            s_if(
                e_call("is_float", vec![e_var("value")]),
                vec![
                    s_return(e_str("float")),
                ],
                vec![],
                None,
            ),
            s_if(
                e_call("is_string", vec![e_var("value")]),
                vec![
                    s_return(e_str("string")),
                ],
                vec![],
                None,
            ),
            s_if(
                e_call("is_array", vec![e_var("value")]),
                vec![
                    s_return(e_str("array")),
                ],
                vec![],
                None,
            ),
            s_return(e_str("resource")),
        ])
        .build()
}

/// Builds the internal helper `__elephc_hash_algo`, transcribed from the PHP form.
pub(super) fn decl_fn_elephc_hash_algo() -> Stmt {
    function("__elephc_hash_algo")
        .param("function", TypeExpr::Str)
        .param("algo", TypeExpr::Str)
        .param("cryptographic", TypeExpr::Bool)
        .returns(TypeExpr::Str)
        .body(vec![
            s_assign("_kind", e_call("elephc_crypto_algo_kind", vec![e_var("algo"), e_call("strlen", vec![e_var("algo")])])),
            s_if(
                e_binop(e_binop(e_var("_kind"), BinOp::Lt, e_int(0)), BinOp::Or, e_binop(e_var("cryptographic"), BinOp::And, e_binop(e_var("_kind"), BinOp::StrictEq, e_int(0)))),
                vec![
                    s_assign("_what", e_ternary(e_var("cryptographic"), e_str("cryptographic hashing algorithm"), e_str("hashing algorithm"))),
                    s_throw(e_new("ValueError", vec![e_binop(e_binop(e_var("function"), BinOp::Concat, e_str("(): Argument #1 ($algo) must be a valid ")), BinOp::Concat, e_var("_what"))])),
                ],
                vec![],
                None,
            ),
            s_return(e_call("strtolower", vec![e_var("algo")])),
        ])
        .build()
}

/// Builds the internal helper `__elephc_hash_spec`, transcribed from the PHP form.
pub(super) fn decl_fn_elephc_hash_spec() -> Stmt {
    function("__elephc_hash_spec")
        .param("function", TypeExpr::Str)
        .param("name", TypeExpr::Str)
        .param("options", t_mixed())
        .returns(TypeExpr::Str)
        .body(vec![
            s_assign("_keyed", e_binop(e_binop(e_var("name"), BinOp::StrictEq, e_str("xxh3")), BinOp::Or, e_binop(e_var("name"), BinOp::StrictEq, e_str("xxh128")))),
            s_assign("_seeded", e_binop(e_binop(e_binop(e_binop(e_binop(e_var("_keyed"), BinOp::Or, e_binop(e_var("name"), BinOp::StrictEq, e_str("murmur3a"))), BinOp::Or, e_binop(e_var("name"), BinOp::StrictEq, e_str("murmur3c"))), BinOp::Or, e_binop(e_var("name"), BinOp::StrictEq, e_str("murmur3f"))), BinOp::Or, e_binop(e_var("name"), BinOp::StrictEq, e_str("xxh32"))), BinOp::Or, e_binop(e_var("name"), BinOp::StrictEq, e_str("xxh64")))),
            s_if(
                e_not(e_var("_seeded")),
                vec![
                    s_return(e_var("name")),
                ],
                vec![],
                None,
            ),
            s_assign("_has_seed", e_call("array_key_exists", vec![e_str("seed"), e_var("options")])),
            s_assign("_has_secret", e_binop(e_var("_keyed"), BinOp::And, e_call("array_key_exists", vec![e_str("secret"), e_var("options")]))),
            s_if(
                e_binop(e_var("_has_seed"), BinOp::And, e_var("_has_secret")),
                vec![
                    s_throw(e_new("Error", vec![e_binop(e_var("name"), BinOp::Concat, e_str(": Only one of seed or secret is to be passed for initialization"))])),
                ],
                vec![],
                None,
            ),
            s_if(
                e_var("_has_seed"),
                vec![
                    s_assign("_seed", e_index(e_var("options"), e_str("seed"))),
                    s_if(
                        e_call("is_int", vec![e_var("_seed")]),
                        vec![
                            s_return(e_binop(e_binop(e_var("name"), BinOp::Concat, e_str("\0S")), BinOp::Concat, e_var("_seed"))),
                        ],
                        vec![],
                        None,
                    ),
                    s_if(
                        e_binop(e_const("PHP_VERSION_ID"), BinOp::GtEq, e_int(80400)),
                        vec![
                            s_assign("_why", e_ternary(e_var("_keyed"), e_str("it is ignored"), e_str("it is the same as setting the seed to 0"))),
                            s_expr(e_call("__elephc_builtin_deprecated", vec![e_binop(e_binop(e_var("function"), BinOp::Concat, e_str("(): Passing a seed of a type other than int is deprecated because ")), BinOp::Concat, e_var("_why"))])),
                        ],
                        vec![],
                        None,
                    ),
                    s_return(e_var("name")),
                ],
                vec![],
                None,
            ),
            s_if(
                e_var("_has_secret"),
                vec![
                    s_assign("_secret", e_index(e_var("options"), e_str("secret"))),
                    s_if(
                        e_not(e_call("is_string", vec![e_var("_secret")])),
                        vec![
                            s_if(
                                e_binop(e_const("PHP_VERSION_ID"), BinOp::GtEq, e_int(80400)),
                                vec![
                                    s_expr(e_call("__elephc_builtin_deprecated", vec![e_binop(e_var("function"), BinOp::Concat, e_str("(): Passing a secret of a type other than string is deprecated because it implicitly converts to a string, potentially hiding bugs"))])),
                                ],
                                vec![],
                                None,
                            ),
                            s_assign("_secret", e_cast(CastType::String, e_var("_secret"))),
                        ],
                        vec![],
                        None,
                    ),
                    s_assign("_length", e_call("strlen", vec![e_var("_secret")])),
                    s_if(
                        e_binop(e_var("_length"), BinOp::Lt, e_int(136)),
                        vec![
                            s_throw(e_new("Error", vec![e_binop(e_binop(e_binop(e_var("name"), BinOp::Concat, e_str(": Secret length must be >= 136 bytes, ")), BinOp::Concat, e_var("_length")), BinOp::Concat, e_str(" bytes passed"))])),
                        ],
                        vec![],
                        None,
                    ),
                    s_if(
                        e_binop(e_var("_length"), BinOp::Gt, e_int(256)),
                        vec![
                            s_expr(e_call("__elephc_builtin_warning", vec![e_binop(e_binop(e_binop(e_var("function"), BinOp::Concat, e_str("(): ")), BinOp::Concat, e_var("name")), BinOp::Concat, e_str(": Secret content exceeding 256 bytes discarded"))])),
                            s_assign("_secret", e_call("substr", vec![e_var("_secret"), e_int(0), e_int(256)])),
                        ],
                        vec![],
                        None,
                    ),
                    s_return(e_binop(e_binop(e_var("name"), BinOp::Concat, e_str("\0X")), BinOp::Concat, e_var("_secret"))),
                ],
                vec![],
                None,
            ),
            s_return(e_var("name")),
        ])
        .build()
}

/// Builds the internal helper `__elephc_hash_path`, transcribed from the PHP form.
pub(super) fn decl_fn_elephc_hash_path() -> Stmt {
    function("__elephc_hash_path")
        .param("function", TypeExpr::Str)
        .param("argument", TypeExpr::Int)
        .param("filename", TypeExpr::Str)
        .returns(TypeExpr::Void)
        .body(vec![
            s_if(
                e_binop(e_call("strpos", vec![e_var("filename"), e_str("\0")]), BinOp::StrictNotEq, e_bool(false)),
                vec![
                    s_throw(e_new("ValueError", vec![e_binop(e_binop(e_binop(e_var("function"), BinOp::Concat, e_str("(): Argument #")), BinOp::Concat, e_var("argument")), BinOp::Concat, e_str(" ($filename) must not contain any null bytes"))])),
                ],
                vec![],
                None,
            ),
        ])
        .build()
}

/// Builds the internal helper `__elephc_hash_open`, transcribed from the PHP form.
pub(super) fn decl_fn_elephc_hash_open() -> Stmt {
    function("__elephc_hash_open")
        .param("function", TypeExpr::Str)
        .param("filename", TypeExpr::Str)
        .param("context", t_mixed())
        .returns(t_mixed())
        .body(vec![
            s_if(
                e_binop(e_var("filename"), BinOp::StrictEq, e_str("")),
                vec![
                    s_throw(e_new("ValueError", vec![e_str("Path must not be empty")])),
                ],
                vec![],
                None,
            ),
            s_assign("_origin", e_binop(e_binop(e_binop(e_var("function"), BinOp::Concat, e_str("(")), BinOp::Concat, e_var("filename")), BinOp::Concat, e_str(")"))),
            s_if(
                e_binop(e_const("PHP_VERSION_ID"), BinOp::GtEq, e_int(80600)),
                vec![
                    s_assign("_origin", e_binop(e_var("function"), BinOp::Concat, e_str("()"))),
                ],
                vec![],
                None,
            ),
            s_assign("_path", e_var("filename")),
            s_if(
                e_binop(e_call("stripos", vec![e_var("filename"), e_str("file://")]), BinOp::StrictEq, e_int(0)),
                vec![
                    s_assign("_path", e_call("substr", vec![e_var("filename"), e_int(7)])),
                    s_if(
                        e_binop(e_call("stripos", vec![e_var("_path"), e_str("localhost/")]), BinOp::StrictEq, e_int(0)),
                        vec![
                            s_assign("_path", e_call("substr", vec![e_var("_path"), e_int(9)])),
                        ],
                        vec![
                        (e_binop(e_var("_path"), BinOp::StrictEq, e_str("")), vec![
                            s_assign("_path", e_str("/")),
                        ]),
                        (e_binop(e_call("substr", vec![e_var("_path"), e_int(0), e_int(1)]), BinOp::StrictNotEq, e_str("/")), vec![
                            s_expr(e_call("__elephc_builtin_warning", vec![e_binop(e_binop(e_var("function"), BinOp::Concat, e_str("(): Remote host file access not supported, ")), BinOp::Concat, e_var("filename"))])),
                            s_expr(e_call("__elephc_builtin_warning", vec![e_binop(e_var("_origin"), BinOp::Concat, e_str(": Failed to open stream: no suitable wrapper could be found"))])),
                            s_return(e_bool(false)),
                        ]),
                    ],
                        None,
                    ),
                ],
                vec![],
                None,
            ),
            s_assign("_local", e_binop(e_call("strpos", vec![e_var("_path"), e_str("://")]), BinOp::StrictEq, e_bool(false))),
            s_if(
                e_binop(e_binop(e_var("_local"), BinOp::And, e_call("is_dir", vec![e_var("_path")])), BinOp::And, e_call("is_readable", vec![e_var("_path")])),
                vec![
                    s_return(e_bool(true)),
                ],
                vec![],
                None,
            ),
            s_if(
                e_var("_local"),
                vec![
                    s_expr(e_call("set_error_handler", vec![e_null()])),
                ],
                vec![],
                None,
            ),
            s_if(
                e_binop(e_var("context"), BinOp::StrictEq, e_null()),
                vec![
                    s_assign("_stream", e_error_suppress(e_call("fopen", vec![e_var("_path"), e_str("rb")]))),
                ],
                vec![],
                Some(vec![
                s_assign("_stream", e_error_suppress(e_call("fopen", vec![e_var("_path"), e_str("rb"), e_bool(false), e_var("context")]))),
            ]),
            ),
            s_if(
                e_var("_local"),
                vec![
                    s_expr(e_call("restore_error_handler", vec![])),
                ],
                vec![],
                None,
            ),
            s_if(
                e_call("is_resource", vec![e_var("_stream")]),
                vec![
                    s_return(e_var("_stream")),
                ],
                vec![],
                None,
            ),
            s_assign("_reason", e_str("operation failed")),
            s_if(
                e_var("_local"),
                vec![
                    s_assign("_length", e_call("elephc_crypto_open_error", vec![e_var("_path"), e_call("strlen", vec![e_var("_path")])])),
                    s_if(
                        e_binop(e_var("_length"), BinOp::GtEq, e_int(0)),
                        vec![
                            s_assign("_reason", e_call("__elephc_hash_out", vec![e_var("_length")])),
                        ],
                        vec![],
                        None,
                    ),
                ],
                vec![],
                None,
            ),
            s_expr(e_call("__elephc_builtin_warning", vec![e_binop(e_binop(e_var("_origin"), BinOp::Concat, e_str(": Failed to open stream: ")), BinOp::Concat, e_var("_reason"))])),
            s_return(e_bool(false)),
        ])
        .build()
}

/// Builds the internal helper `__elephc_hash_read_failed`, transcribed from the PHP form.
pub(super) fn decl_fn_elephc_hash_read_failed() -> Stmt {
    function("__elephc_hash_read_failed")
        .param("function", TypeExpr::Str)
        .returns(TypeExpr::Void)
        .body(vec![
            s_expr(e_call("__elephc_builtin_notice", vec![e_binop(e_var("function"), BinOp::Concat, e_str("(): Read of 8192 bytes failed with errno=21 Is a directory"))])),
        ])
        .build()
}

/// Builds the internal helper `__elephc_hash_read_failed_throwing`, transcribed from the PHP form.
pub(super) fn decl_fn_elephc_hash_read_failed_throwing() -> Stmt {
    function("__elephc_hash_read_failed_throwing")
        .param("function", TypeExpr::Str)
        .returns(TypeExpr::Void)
        .body(vec![
            s_expr(e_call("set_error_handler", vec![e_null()])),
            s_expr(e_call("__elephc_hash_read_failed", vec![e_var("function")])),
            s_expr(e_call("restore_error_handler", vec![])),
        ])
        .build()
}

/// Builds the internal helper `__elephc_hash_feed`, transcribed from the PHP form.
pub(super) fn decl_fn_elephc_hash_feed() -> Stmt {
    function("__elephc_hash_feed")
        .param("raw", t_mixed())
        .param("stream", t_mixed())
        .param("limit", TypeExpr::Int)
        .returns(TypeExpr::Int)
        .body(vec![
            s_assign("_total", e_int(0)),
            s_while(e_binop(e_binop(e_var("limit"), BinOp::Lt, e_int(0)), BinOp::Or, e_binop(e_var("_total"), BinOp::Lt, e_var("limit"))), vec![
                s_assign("_want", e_int(8192)),
                s_if(
                    e_binop(e_binop(e_var("limit"), BinOp::GtEq, e_int(0)), BinOp::And, e_binop(e_binop(e_var("limit"), BinOp::Sub, e_var("_total")), BinOp::Lt, e_var("_want"))),
                    vec![
                        s_assign("_want", e_binop(e_var("limit"), BinOp::Sub, e_var("_total"))),
                    ],
                    vec![],
                    None,
                ),
                s_assign("_chunk", e_call("fread", vec![e_var("stream"), e_var("_want")])),
                s_if(
                    e_binop(e_binop(e_var("_chunk"), BinOp::StrictEq, e_bool(false)), BinOp::Or, e_binop(e_var("_chunk"), BinOp::StrictEq, e_str(""))),
                    vec![
                        s_break(1),
                    ],
                    vec![],
                    None,
                ),
                s_expr(e_call("__elephc_hash_ctx_update", vec![e_var("raw"), e_var("_chunk")])),
                s_assign("_total", e_binop(e_var("_total"), BinOp::Add, e_call("strlen", vec![e_var("_chunk")]))),
            ]),
            s_return(e_var("_total")),
        ])
        .build()
}

/// Builds the internal helper `__elephc_hash_stream_digest`, transcribed from the PHP form.
pub(super) fn decl_fn_elephc_hash_stream_digest() -> Stmt {
    function("__elephc_hash_stream_digest")
        .param("spec", TypeExpr::Str)
        .param("stream", t_mixed())
        .param("binary", TypeExpr::Bool)
        .returns(TypeExpr::Str)
        .body(vec![
            s_assign("_raw", e_call("__elephc_hash_ctx_init", vec![e_var("spec")])),
            s_expr(e_call("__elephc_hash_feed", vec![e_var("_raw"), e_var("stream"), e_neg(e_int(1))])),
            s_expr(e_call("fclose", vec![e_var("stream")])),
            s_return(e_call("__elephc_hash_ctx_final", vec![e_var("_raw"), e_var("binary")])),
        ])
        .build()
}

/// Builds the internal helper `__elephc_hash_live`, transcribed from the PHP form.
pub(super) fn decl_fn_elephc_hash_live() -> Stmt {
    function("__elephc_hash_live")
        .param("function", TypeExpr::Str)
        .param("context", t_class("HashContext"))
        .returns(TypeExpr::Void)
        .body(vec![
            s_if(
                e_prop(e_var("context"), "__elephc_finalized"),
                vec![
                    s_throw(e_new("TypeError", vec![e_binop(e_var("function"), BinOp::Concat, e_str("(): Argument #1 ($context) must be a valid, non-finalized HashContext"))])),
                ],
                vec![],
                None,
            ),
        ])
        .build()
}

/// Builds the internal helper `__elephc_hash_arity`, transcribed from the PHP form.
pub(super) fn decl_fn_elephc_hash_arity() -> Stmt {
    function("__elephc_hash_arity")
        .param("function", TypeExpr::Str)
        .param("count", TypeExpr::Int)
        .returns(TypeExpr::Void)
        .body(vec![
            s_if(
                e_binop(e_var("count"), BinOp::Lt, e_int(2)),
                vec![
                    s_throw(e_new("ArgumentCountError", vec![e_binop(e_binop(e_binop(e_var("function"), BinOp::Concat, e_str("() expects at least 2 arguments, ")), BinOp::Concat, e_var("count")), BinOp::Concat, e_str(" given"))])),
                ],
                vec![],
                None,
            ),
            s_if(
                e_binop(e_var("count"), BinOp::Gt, e_int(4)),
                vec![
                    s_throw(e_new("ArgumentCountError", vec![e_binop(e_binop(e_binop(e_var("function"), BinOp::Concat, e_str("() expects at most 4 arguments, ")), BinOp::Concat, e_var("count")), BinOp::Concat, e_str(" given"))])),
                ],
                vec![],
                None,
            ),
        ])
        .build()
}

/// Builds the internal helper `__elephc_hash_unset`, transcribed from the PHP form.
pub(super) fn decl_fn_elephc_hash_unset() -> Stmt {
    function("__elephc_hash_unset")
        .param("value", t_mixed())
        .returns(TypeExpr::Bool)
        .body(vec![
            s_return(e_binop(e_call("is_array", vec![e_var("value")]), BinOp::And, e_call("isset", vec![e_index(e_var("value"), e_str("\0elephc_hash_unset"))]))),
        ])
        .build()
}

/// Builds the internal helper `__elephc_hash_string`, transcribed from the PHP form.
pub(super) fn decl_fn_elephc_hash_string() -> Stmt {
    function("__elephc_hash_string")
        .param("function", TypeExpr::Str)
        .param("position", TypeExpr::Int)
        .param("name", TypeExpr::Str)
        .param("value", t_mixed())
        .returns(TypeExpr::Str)
        .body(vec![
            s_if(
                e_call("is_string", vec![e_var("value")]),
                vec![
                    s_return(e_var("value")),
                ],
                vec![],
                None,
            ),
            s_if(
                e_binop(e_binop(e_call("is_int", vec![e_var("value")]), BinOp::Or, e_call("is_float", vec![e_var("value")])), BinOp::Or, e_call("is_bool", vec![e_var("value")])),
                vec![
                    s_return(e_cast(CastType::String, e_var("value"))),
                ],
                vec![],
                None,
            ),
            s_if(
                e_call("is_null", vec![e_var("value")]),
                vec![
                    s_if(
                        e_binop(e_const("PHP_VERSION_ID"), BinOp::GtEq, e_int(80100)),
                        vec![
                            s_expr(e_call("__elephc_builtin_deprecated", vec![e_binop(e_binop(e_binop(e_binop(e_binop(e_var("function"), BinOp::Concat, e_str("(): Passing null to parameter #")), BinOp::Concat, e_var("position")), BinOp::Concat, e_str(" ($")), BinOp::Concat, e_var("name")), BinOp::Concat, e_str(") of type string is deprecated"))])),
                        ],
                        vec![],
                        None,
                    ),
                    s_return(e_str("")),
                ],
                vec![],
                None,
            ),
            s_if(
                e_instance_of(e_var("value"), "Stringable"),
                vec![
                    s_return(e_method_call(e_var("value"), "__toString", vec![])),
                ],
                vec![],
                None,
            ),
            s_throw(e_new("TypeError", vec![e_binop(e_binop(e_binop(e_binop(e_binop(e_binop(e_binop(e_var("function"), BinOp::Concat, e_str("(): Argument #")), BinOp::Concat, e_var("position")), BinOp::Concat, e_str(" ($")), BinOp::Concat, e_var("name")), BinOp::Concat, e_str(") must be of type string, ")), BinOp::Concat, e_call("__elephc_hash_type_name", vec![e_var("value")])), BinOp::Concat, e_str(" given"))])),
        ])
        .build()
}

/// Builds the internal helper `__elephc_hash_binary`, transcribed from the PHP form.
pub(super) fn decl_fn_elephc_hash_binary() -> Stmt {
    function("__elephc_hash_binary")
        .param("function", TypeExpr::Str)
        .param("binary", t_mixed())
        .returns(TypeExpr::Bool)
        .body(vec![
            s_if(
                e_call("is_bool", vec![e_var("binary")]),
                vec![
                    s_return(e_var("binary")),
                ],
                vec![],
                None,
            ),
            s_if(
                e_binop(e_binop(e_call("is_int", vec![e_var("binary")]), BinOp::Or, e_call("is_float", vec![e_var("binary")])), BinOp::Or, e_call("is_string", vec![e_var("binary")])),
                vec![
                    s_return(e_cast(CastType::Bool, e_var("binary"))),
                ],
                vec![],
                None,
            ),
            s_if(
                e_call("is_null", vec![e_var("binary")]),
                vec![
                    s_if(
                        e_binop(e_const("PHP_VERSION_ID"), BinOp::GtEq, e_int(80100)),
                        vec![
                            s_expr(e_call("__elephc_builtin_deprecated", vec![e_binop(e_var("function"), BinOp::Concat, e_str("(): Passing null to parameter #3 ($binary) of type bool is deprecated"))])),
                        ],
                        vec![],
                        None,
                    ),
                    s_return(e_bool(false)),
                ],
                vec![],
                None,
            ),
            s_throw(e_new("TypeError", vec![e_binop(e_binop(e_binop(e_var("function"), BinOp::Concat, e_str("(): Argument #3 ($binary) must be of type bool, ")), BinOp::Concat, e_call("__elephc_hash_type_name", vec![e_var("binary")])), BinOp::Concat, e_str(" given"))])),
        ])
        .build()
}

/// Builds the internal helper `__elephc_hash_opts`, transcribed from the PHP form.
pub(super) fn decl_fn_elephc_hash_opts() -> Stmt {
    function("__elephc_hash_opts")
        .param_default("algo", t_mixed(), e_array_assoc(vec![(e_str("\0elephc_hash_unset"), e_int(1))]))
        .param_default("data", t_mixed(), e_array_assoc(vec![(e_str("\0elephc_hash_unset"), e_int(1))]))
        .param_default("binary", t_mixed(), e_bool(false))
        .param_default("options", t_mixed(), e_array(vec![]))
        .returns(TypeExpr::Str)
        .body(vec![
            s_assign("_count", e_call("func_num_args", vec![])),
            s_expr(e_call("__elephc_hash_arity", vec![e_str("hash"), e_var("_count")])),
            s_if(
                e_call("__elephc_hash_unset", vec![e_var("algo")]),
                vec![
                    s_throw(e_new("ArgumentCountError", vec![e_str("hash(): Argument #1 ($algo) not passed")])),
                ],
                vec![],
                None,
            ),
            s_if(
                e_call("__elephc_hash_unset", vec![e_var("data")]),
                vec![
                    s_throw(e_new("ArgumentCountError", vec![e_str("hash(): Argument #2 ($data) not passed")])),
                ],
                vec![],
                None,
            ),
            s_assign("_algo", e_call("__elephc_hash_string", vec![e_str("hash"), e_int(1), e_str("algo"), e_var("algo")])),
            s_assign("_data", e_call("__elephc_hash_string", vec![e_str("hash"), e_int(2), e_str("data"), e_var("data")])),
            s_assign("_binary", e_call("__elephc_hash_binary", vec![e_str("hash"), e_var("binary")])),
            s_if(
                e_not(e_call("is_array", vec![e_var("options")])),
                vec![
                    s_throw(e_new("TypeError", vec![e_binop(e_binop(e_str("hash(): Argument #4 ($options) must be of type array, "), BinOp::Concat, e_call("__elephc_hash_type_name", vec![e_var("options")])), BinOp::Concat, e_str(" given"))])),
                ],
                vec![],
                None,
            ),
            s_assign("_name", e_call("__elephc_hash_algo", vec![e_str("hash"), e_var("_algo"), e_bool(false)])),
            s_assign("_raw", e_call("__elephc_hash_ctx_init", vec![e_call("__elephc_hash_spec", vec![e_str("hash"), e_var("_name"), e_var("options")])])),
            s_expr(e_call("__elephc_hash_ctx_update", vec![e_var("_raw"), e_var("_data")])),
            s_return(e_call("__elephc_hash_ctx_final", vec![e_var("_raw"), e_var("_binary")])),
        ])
        .build()
}

/// Builds the internal helper `__elephc_hash_file_opts`, transcribed from the PHP form.
pub(super) fn decl_fn_elephc_hash_file_opts() -> Stmt {
    function("__elephc_hash_file_opts")
        .param_default("algo", t_mixed(), e_array_assoc(vec![(e_str("\0elephc_hash_unset"), e_int(1))]))
        .param_default("filename", t_mixed(), e_array_assoc(vec![(e_str("\0elephc_hash_unset"), e_int(1))]))
        .param_default("binary", t_mixed(), e_bool(false))
        .param_default("options", t_mixed(), e_array(vec![]))
        .returns(t_union(vec![TypeExpr::Str, TypeExpr::False]))
        .body(vec![
            s_assign("_count", e_call("func_num_args", vec![])),
            s_expr(e_call("__elephc_hash_arity", vec![e_str("hash_file"), e_var("_count")])),
            s_if(
                e_call("__elephc_hash_unset", vec![e_var("algo")]),
                vec![
                    s_throw(e_new("ArgumentCountError", vec![e_str("hash_file(): Argument #1 ($algo) not passed")])),
                ],
                vec![],
                None,
            ),
            s_if(
                e_call("__elephc_hash_unset", vec![e_var("filename")]),
                vec![
                    s_throw(e_new("ArgumentCountError", vec![e_str("hash_file(): Argument #2 ($filename) not passed")])),
                ],
                vec![],
                None,
            ),
            s_assign("_algo", e_call("__elephc_hash_string", vec![e_str("hash_file"), e_int(1), e_str("algo"), e_var("algo")])),
            s_assign("_filename", e_call("__elephc_hash_string", vec![e_str("hash_file"), e_int(2), e_str("filename"), e_var("filename")])),
            s_assign("_binary", e_call("__elephc_hash_binary", vec![e_str("hash_file"), e_var("binary")])),
            s_if(
                e_not(e_call("is_array", vec![e_var("options")])),
                vec![
                    s_throw(e_new("TypeError", vec![e_binop(e_binop(e_str("hash_file(): Argument #4 ($options) must be of type array, "), BinOp::Concat, e_call("__elephc_hash_type_name", vec![e_var("options")])), BinOp::Concat, e_str(" given"))])),
                ],
                vec![],
                None,
            ),
            s_assign("_name", e_call("__elephc_hash_algo", vec![e_str("hash_file"), e_var("_algo"), e_bool(false)])),
            s_expr(e_call("__elephc_hash_path", vec![e_str("hash_file"), e_int(2), e_var("_filename")])),
            s_assign("_stream", e_call("__elephc_hash_open", vec![e_str("hash_file"), e_var("_filename"), e_null()])),
            s_if(
                e_binop(e_var("_stream"), BinOp::StrictEq, e_bool(false)),
                vec![
                    s_return(e_bool(false)),
                ],
                vec![],
                None,
            ),
            s_try(vec![
                s_assign("_spec", e_call("__elephc_hash_spec", vec![e_str("hash_file"), e_var("_name"), e_var("options")])),
            ], vec![
                (vec!["Throwable"], Some("_error"), vec![
                    s_if(
                        e_binop(e_var("_stream"), BinOp::StrictEq, e_bool(true)),
                        vec![
                            s_expr(e_call("__elephc_hash_read_failed_throwing", vec![e_str("hash_file")])),
                        ],
                        vec![],
                        Some(vec![
                        s_expr(e_call("fclose", vec![e_var("_stream")])),
                    ]),
                    ),
                    s_throw(e_var("_error")),
                ]),
            ], None),
            s_if(
                e_binop(e_var("_stream"), BinOp::StrictEq, e_bool(true)),
                vec![
                    s_expr(e_call("__elephc_hash_read_failed", vec![e_str("hash_file")])),
                    s_return(e_bool(false)),
                ],
                vec![],
                None,
            ),
            s_return(e_call("__elephc_hash_stream_digest", vec![e_var("_spec"), e_var("_stream"), e_var("_binary")])),
        ])
        .build()
}
