//! Purpose:
//! Builds PHP's tokenizer functions and `PhpToken` as AST.
//!
//! Called from:
//! - `crate::tokenizer_prelude::tokenizer_declarations()`.
//!
//! Key details:
//! - `tests/fixtures/preludes/tokenizer.php` is the commented PHP reference: a parity test keeps both equal.

use crate::parser::ast::{BinOp, CType, CastType, Program, Stmt, TypeExpr};
use crate::source::SourceMode;
use super::IniMemorySource;
use crate::synthetic_class::*;

/// Builds extern function `elephc_tokenizer_scan`.
fn decl_extern_elephc_tokenizer_scan() -> Stmt {
    extern_fn("elephc_tokenizer_scan", "elephc_tokenizer")
        .param("source", CType::Str)
        .param("len", CType::Int)
        .param("flags", CType::Int)
        .returns(CType::Ptr)
        .build()
}

/// Builds extern function `elephc_tokenizer_count`.
fn decl_extern_elephc_tokenizer_count() -> Stmt {
    extern_fn("elephc_tokenizer_count", "elephc_tokenizer")
        .param("scan", CType::Ptr)
        .returns(CType::Int)
        .build()
}

/// Builds extern function `elephc_tokenizer_field`.
fn decl_extern_elephc_tokenizer_field() -> Stmt {
    extern_fn("elephc_tokenizer_field", "elephc_tokenizer")
        .param("scan", CType::Ptr)
        .param("index", CType::Int)
        .param("field", CType::Int)
        .returns(CType::Int)
        .build()
}

/// Builds extern function `elephc_tokenizer_error`.
fn decl_extern_elephc_tokenizer_error() -> Stmt {
    extern_fn("elephc_tokenizer_error", "elephc_tokenizer")
        .param("scan", CType::Ptr)
        .returns(CType::Str)
        .build()
}

/// Builds extern function `elephc_tokenizer_error_line`.
fn decl_extern_elephc_tokenizer_error_line() -> Stmt {
    extern_fn("elephc_tokenizer_error_line", "elephc_tokenizer")
        .param("scan", CType::Ptr)
        .returns(CType::Int)
        .build()
}

/// Builds extern function `elephc_tokenizer_warning_count`.
fn decl_extern_elephc_tokenizer_warning_count() -> Stmt {
    extern_fn("elephc_tokenizer_warning_count", "elephc_tokenizer")
        .param("scan", CType::Ptr)
        .returns(CType::Int)
        .build()
}

/// Builds extern function `elephc_tokenizer_warning_message`.
fn decl_extern_elephc_tokenizer_warning_message() -> Stmt {
    extern_fn("elephc_tokenizer_warning_message", "elephc_tokenizer")
        .param("scan", CType::Ptr)
        .param("index", CType::Int)
        .returns(CType::Str)
        .build()
}

/// Builds extern function `elephc_tokenizer_warning_line`.
fn decl_extern_elephc_tokenizer_warning_line() -> Stmt {
    extern_fn("elephc_tokenizer_warning_line", "elephc_tokenizer")
        .param("scan", CType::Ptr)
        .param("index", CType::Int)
        .returns(CType::Int)
        .build()
}

/// Builds extern function `elephc_tokenizer_warning_pos`.
fn decl_extern_elephc_tokenizer_warning_pos() -> Stmt {
    extern_fn("elephc_tokenizer_warning_pos", "elephc_tokenizer")
        .param("scan", CType::Ptr)
        .param("index", CType::Int)
        .returns(CType::Int)
        .build()
}

/// Builds extern function `elephc_tokenizer_warning_severity`.
fn decl_extern_elephc_tokenizer_warning_severity() -> Stmt {
    extern_fn("elephc_tokenizer_warning_severity", "elephc_tokenizer")
        .param("scan", CType::Ptr)
        .param("index", CType::Int)
        .returns(CType::Int)
        .build()
}

/// Builds extern function `elephc_tokenizer_release`.
fn decl_extern_elephc_tokenizer_release() -> Stmt {
    extern_fn("elephc_tokenizer_release", "elephc_tokenizer")
        .param("scan", CType::Ptr)
        .returns(CType::Void)
        .build()
}

/// Builds extern function `elephc_tokenizer_name`.
fn decl_extern_elephc_tokenizer_name() -> Stmt {
    extern_fn("elephc_tokenizer_name", "elephc_tokenizer")
        .param("id", CType::Int)
        .returns(CType::Str)
        .build()
}

/// Builds function `__elephc_tokenizer_memory_limit`, which returns -1 when nothing bounds the heap.
///
/// Without Core INI state the compiled heap capacity is the only limit.
fn decl_fn_elephc_tokenizer_memory_limit(heap_size: usize, ini_source: IniMemorySource) -> Stmt {
    let body = match ini_source {
        IniMemorySource::Core => vec![
            s_assign("limit", e_call("__elephc_memory_limit_raw", vec![])),
            s_if(
                e_binop(e_binop(e_var("limit"), BinOp::StrictEq, e_str("")), BinOp::Or, e_binop(e_var("limit"), BinOp::StrictEq, e_str("-1"))),
                vec![
                    s_return(e_neg(e_int(1))),
                ],
                vec![],
                None,
            ),
            s_return(e_call("__elephc_ini_quantity", vec![e_var("limit")])),
        ],
        IniMemorySource::None => vec![s_return(e_int(heap_size as i64))],
    };
    function("__elephc_tokenizer_memory_limit")
        .returns(TypeExpr::Int)
        .body(body)
        .build()
}

/// Builds function `token_get_all`.
fn decl_fn_token_get_all() -> Stmt {
    function("token_get_all")
        .param("code", TypeExpr::Str)
        .param_default("flags", TypeExpr::Int, e_int(0))
        .returns(t_array())
        .body(vec![
            s_assign("scan", e_call("elephc_tokenizer_scan", vec![e_var("code"), e_call("strlen", vec![e_var("code")]), e_var("flags")])),
            s_try(vec![
                s_assign("count", e_call("elephc_tokenizer_count", vec![e_var("scan")])),
                s_if(
                    e_binop(e_var("count"), BinOp::Lt, e_int(0)),
                    vec![
                        s_assign("warningCount", e_call("elephc_tokenizer_warning_count", vec![e_var("scan")])),
                        s_for(Some(s_assign("w", e_int(0))), Some(e_binop(e_var("w"), BinOp::Lt, e_var("warningCount"))), Some(s_expr(e_post_inc("w"))), vec![
                            s_assign("message", e_call("elephc_tokenizer_warning_message", vec![e_var("scan"), e_var("w")])),
                            s_if(
                                e_binop(e_call("elephc_tokenizer_warning_severity", vec![e_var("scan"), e_var("w")]), BinOp::StrictEq, e_int(2)),
                                vec![
                                    s_expr(e_call("__elephc_builtin_warning_at", vec![e_var("message"), e_call("elephc_tokenizer_warning_line", vec![e_var("scan"), e_var("w")])])),
                                ],
                                vec![],
                                Some(vec![
                                s_expr(e_call("__elephc_builtin_deprecated_at", vec![e_var("message"), e_call("elephc_tokenizer_warning_line", vec![e_var("scan"), e_var("w")])])),
                            ]),
                            ),
                        ]),
                        s_assign("message", e_call("elephc_tokenizer_error", vec![e_var("scan")])),
                        s_if(
                            e_binop(e_var("message"), BinOp::StrictEq, e_str("__HALT_COMPILER() can only be used from the outermost scope")),
                            vec![
                                s_assign("error", e_new_fq("CompileError", vec![e_var("message")])),
                            ],
                            vec![],
                            Some(vec![
                            s_assign("error", e_new_fq("ParseError", vec![e_var("message")])),
                        ]),
                        ),
                        s_expr(e_call("__elephc_tokenizer_error_location", vec![e_var("error"), e_call("elephc_tokenizer_error_line", vec![e_var("scan")])])),
                        s_throw(e_var("error")),
                    ],
                    vec![],
                    None,
                ),
                s_assign("limit", e_call("__elephc_tokenizer_memory_limit", vec![])),
                s_assign("need", e_binop(e_call("strlen", vec![e_var("code")]), BinOp::Add, e_binop(e_var("count"), BinOp::Mul, e_int(256)))),
                s_if(
                    e_binop(e_binop(e_var("limit"), BinOp::GtEq, e_int(0)), BinOp::And, e_binop(e_var("need"), BinOp::Gt, e_var("limit"))),
                    vec![
                        s_assign("frames", e_call("debug_backtrace", vec![e_const("DEBUG_BACKTRACE_IGNORE_ARGS"), e_int(4)])),
                        s_assign("origin", e_null_coalesce(e_index(e_var("frames"), e_int(0)), e_array(vec![]))),
                        s_foreach(e_var("frames"), None, "frame", vec![
                            s_if(
                                e_binop(e_binop(e_null_coalesce(e_index(e_var("frame"), e_str("class")), e_str("")), BinOp::StrictEq, e_str("PhpToken")), BinOp::And, e_binop(e_null_coalesce(e_index(e_var("frame"), e_str("function")), e_str("")), BinOp::StrictEq, e_str("tokenize"))),
                                vec![
                                    s_assign("origin", e_var("frame")),
                                    s_break(1),
                                ],
                                vec![],
                                None,
                            ),
                        ]),
                        s_synthetic(vec![
                            s_echo(e_str("Fatal error: Allowed memory size of ")),
                            s_echo(e_var("limit")),
                            s_echo(e_str(" bytes exhausted (tried to allocate ")),
                            s_echo(e_var("need")),
                            s_echo(e_str(" bytes) in ")),
                            s_echo(e_null_coalesce(e_index(e_var("origin"), e_str("file")), e_str("unknown"))),
                            s_echo(e_str(" on line ")),
                            s_echo(e_null_coalesce(e_index(e_var("origin"), e_str("line")), e_int(0))),
                            s_echo(e_str("\n")),
                        ]),
                        s_expr(e_call("exit", vec![e_int(255)])),
                    ],
                    vec![],
                    None,
                ),
                s_assign("warningCount", e_call("elephc_tokenizer_warning_count", vec![e_var("scan")])),
                s_for(Some(s_assign("w", e_int(0))), Some(e_binop(e_var("w"), BinOp::Lt, e_var("warningCount"))), Some(s_expr(e_post_inc("w"))), vec![
                    s_assign("message", e_call("elephc_tokenizer_warning_message", vec![e_var("scan"), e_var("w")])),
                    s_if(
                        e_binop(e_call("elephc_tokenizer_warning_severity", vec![e_var("scan"), e_var("w")]), BinOp::StrictEq, e_int(2)),
                        vec![
                            s_expr(e_call("__elephc_builtin_warning_at", vec![e_var("message"), e_call("elephc_tokenizer_warning_line", vec![e_var("scan"), e_var("w")])])),
                        ],
                        vec![],
                        Some(vec![
                        s_expr(e_call("__elephc_builtin_deprecated_at", vec![e_var("message"), e_call("elephc_tokenizer_warning_line", vec![e_var("scan"), e_var("w")])])),
                    ]),
                    ),
                ]),
                s_assign("result", e_array(vec![])),
                s_for(Some(s_assign("i", e_int(0))), Some(e_binop(e_var("i"), BinOp::Lt, e_var("count"))), Some(s_expr(e_post_inc("i"))), vec![
                    s_assign("id", e_call("elephc_tokenizer_field", vec![e_var("scan"), e_var("i"), e_int(0)])),
                    s_assign("pos", e_call("elephc_tokenizer_field", vec![e_var("scan"), e_var("i"), e_int(1)])),
                    s_assign("len", e_call("elephc_tokenizer_field", vec![e_var("scan"), e_var("i"), e_int(2)])),
                    s_assign("line", e_call("elephc_tokenizer_field", vec![e_var("scan"), e_var("i"), e_int(3)])),
                    s_assign("text", e_call("substr", vec![e_var("code"), e_var("pos"), e_var("len")])),
                    s_if(
                        e_binop(e_var("id"), BinOp::Lt, e_int(256)),
                        vec![
                            s_array_push("result", e_var("text")),
                        ],
                        vec![],
                        Some(vec![
                        s_array_push("result", e_array(vec![e_var("id"), e_var("text"), e_var("line")])),
                    ]),
                    ),
                ]),
                s_return(e_var("result")),
            ], vec![
            ], Some(vec![
                s_expr(e_call("elephc_tokenizer_release", vec![e_var("scan")])),
            ])),
        ])
        .build()
}

/// Builds function `token_name`.
fn decl_fn_token_name() -> Stmt {
    function("token_name")
        .param("id", TypeExpr::Int)
        .returns(TypeExpr::Str)
        .body(vec![
            s_return(e_call("elephc_tokenizer_name", vec![e_var("id")])),
        ])
        .build()
}

/// Builds class `PhpToken`.
fn decl_class_phptoken() -> Stmt {
    class("PhpToken")
        .implements("\\Stringable")
        .prop("id", TypeExpr::Int, None)
        .prop("text", TypeExpr::Str, None)
        .prop("line", TypeExpr::Int, None)
        .prop("pos", TypeExpr::Int, None)
        .method(
            method("__construct")
                .final_()
                .param("id", TypeExpr::Int)
                .param("text", TypeExpr::Str)
                .param_default("line", TypeExpr::Int, e_neg(e_int(1)))
                .param_default("pos", TypeExpr::Int, e_neg(e_int(1)))
                .body(vec![
                    s_prop_assign(e_this(), "id", e_var("id")),
                    s_prop_assign(e_this(), "text", e_var("text")),
                    s_prop_assign(e_this(), "line", e_var("line")),
                    s_prop_assign(e_this(), "pos", e_var("pos")),
                ]),
        )
        .method(
            method("getTokenName")
                .returns(t_nullable(TypeExpr::Str))
                .body(vec![
                    s_assign("id", e_this_prop("id")),
                    s_if(
                        e_binop(e_var("id"), BinOp::Lt, e_int(256)),
                        vec![
                            s_return(e_call("chr", vec![e_var("id")])),
                        ],
                        vec![],
                        None,
                    ),
                    s_assign("name", e_call("token_name", vec![e_var("id")])),
                    s_if(
                        e_binop(e_var("name"), BinOp::StrictEq, e_str("UNKNOWN")),
                        vec![
                            s_return(e_null()),
                        ],
                        vec![],
                        None,
                    ),
                    s_return(e_var("name")),
                ]),
        )
        .method(
            method("is")
                .param("kind", t_mixed())
                .returns(TypeExpr::Bool)
                .body(vec![
                    s_if(
                        e_call("is_int", vec![e_var("kind")]),
                        vec![
                            s_return(e_binop(e_this_prop("id"), BinOp::StrictEq, e_var("kind"))),
                        ],
                        vec![],
                        None,
                    ),
                    s_if(
                        e_call("is_string", vec![e_var("kind")]),
                        vec![
                            s_return(e_binop(e_this_prop("text"), BinOp::StrictEq, e_var("kind"))),
                        ],
                        vec![],
                        None,
                    ),
                    s_if(
                        e_call("is_array", vec![e_var("kind")]),
                        vec![
                            s_foreach(e_var("kind"), None, "entry", vec![
                                s_if(
                                    e_call("is_int", vec![e_var("entry")]),
                                    vec![
                                        s_if(
                                            e_binop(e_this_prop("id"), BinOp::StrictEq, e_var("entry")),
                                            vec![
                                                s_return(e_bool(true)),
                                            ],
                                            vec![],
                                            None,
                                        ),
                                    ],
                                    vec![
                                    (e_call("is_string", vec![e_var("entry")]), vec![
                                        s_if(
                                            e_binop(e_this_prop("text"), BinOp::StrictEq, e_var("entry")),
                                            vec![
                                                s_return(e_bool(true)),
                                            ],
                                            vec![],
                                            None,
                                        ),
                                    ]),
                                ],
                                    Some(vec![
                                    s_throw(e_new_fq("TypeError", vec![e_binop(e_binop(e_str("PhpToken::is(): Argument #1 ($kind) must only have elements of type string|int, "), BinOp::Concat, e_ternary(e_call("is_object", vec![e_var("entry")]), e_call("get_class", vec![e_var("entry")]), e_ternary(e_call("is_bool", vec![e_var("entry")]), e_ternary(e_var("entry"), e_str("true"), e_str("false")), e_call("str_replace", vec![e_str("double"), e_str("float"), e_call("strtolower", vec![e_call("gettype", vec![e_var("entry")])])])))), BinOp::Concat, e_str(" given"))])),
                                ]),
                                ),
                            ]),
                            s_return(e_bool(false)),
                        ],
                        vec![],
                        None,
                    ),
                    s_throw(e_new_fq("TypeError", vec![e_binop(e_binop(e_str("PhpToken::is(): Argument #1 ($kind) must be of type string|int|array, "), BinOp::Concat, e_ternary(e_call("is_object", vec![e_var("kind")]), e_call("get_class", vec![e_var("kind")]), e_ternary(e_call("is_bool", vec![e_var("kind")]), e_ternary(e_var("kind"), e_str("true"), e_str("false")), e_call("str_replace", vec![e_str("double"), e_str("float"), e_call("strtolower", vec![e_call("gettype", vec![e_var("kind")])])])))), BinOp::Concat, e_str(" given"))])),
                ]),
        )
        .method(
            method("isIgnorable")
                .returns(TypeExpr::Bool)
                .body(vec![
                    s_assign("id", e_this_prop("id")),
                    s_return(e_binop(e_binop(e_binop(e_binop(e_var("id"), BinOp::StrictEq, e_const("T_WHITESPACE")), BinOp::Or, e_binop(e_var("id"), BinOp::StrictEq, e_const("T_COMMENT"))), BinOp::Or, e_binop(e_var("id"), BinOp::StrictEq, e_const("T_DOC_COMMENT"))), BinOp::Or, e_binop(e_var("id"), BinOp::StrictEq, e_const("T_OPEN_TAG")))),
                ]),
        )
        .method(
            method("__toString")
                .returns(TypeExpr::Str)
                .body(vec![
                    s_return(e_this_prop("text")),
                ]),
        )
        .method(
            method("tokenize")
                .static_()
                .param("code", TypeExpr::Str)
                .param_default("flags", TypeExpr::Int, e_int(0))
                .returns(t_array())
                .body(vec![
                    s_assign("called", e_static_class()),
                    s_if(
                        e_call("__elephc_class_is_abstract", vec![e_var("called")]),
                        vec![
                            s_throw(e_new_fq("Error", vec![e_binop(e_str("Cannot instantiate abstract class "), BinOp::Concat, e_var("called"))])),
                        ],
                        vec![],
                        None,
                    ),
                    s_assign("tokens", e_call("token_get_all", vec![e_var("code"), e_var("flags")])),
                    s_assign("result", e_array(vec![])),
                    s_assign("line", e_int(1)),
                    s_assign("pos", e_int(0)),
                    s_foreach(e_var("tokens"), None, "token", vec![
                        s_if(
                            e_call("is_array", vec![e_var("token")]),
                            vec![
                                s_assign("id", e_cast(CastType::Int, e_index(e_var("token"), e_int(0)))),
                                s_assign("text", e_cast(CastType::String, e_index(e_var("token"), e_int(1)))),
                                s_assign("line", e_cast(CastType::Int, e_index(e_var("token"), e_int(2)))),
                            ],
                            vec![],
                            Some(vec![
                            s_assign("text", e_cast(CastType::String, e_var("token"))),
                            s_assign("id", e_call("ord", vec![e_index(e_var("text"), e_binop(e_call("strlen", vec![e_var("text")]), BinOp::Sub, e_int(1)))])),
                        ]),
                        ),
                        s_array_push("result", e_new_static(vec![e_var("id"), e_var("text"), e_var("line"), e_var("pos")])),
                        s_assign("pos", e_binop(e_var("pos"), BinOp::Add, e_call("strlen", vec![e_var("text")]))),
                        s_assign("line", e_binop(e_var("line"), BinOp::Add, e_binop(e_binop(e_call("substr_count", vec![e_var("text"), e_str("\n")]), BinOp::Add, e_call("substr_count", vec![e_var("text"), e_str("\r")])), BinOp::Sub, e_call("substr_count", vec![e_var("text"), e_str("\r\n")])))),
                    ]),
                    s_return(e_var("result")),
                ]),
        )
        .build()
}

/// Builds the surface for one compiled heap capacity and `memory_limit` source.
pub(super) fn declarations(heap_size: usize, ini_source: IniMemorySource) -> Program {
    prelude_declarations(SourceMode::Internal, || {
        vec![
            decl_extern_elephc_tokenizer_scan(),
            decl_extern_elephc_tokenizer_count(),
            decl_extern_elephc_tokenizer_field(),
            decl_extern_elephc_tokenizer_error(),
            decl_extern_elephc_tokenizer_error_line(),
            decl_extern_elephc_tokenizer_warning_count(),
            decl_extern_elephc_tokenizer_warning_message(),
            decl_extern_elephc_tokenizer_warning_line(),
            decl_extern_elephc_tokenizer_warning_pos(),
            decl_extern_elephc_tokenizer_warning_severity(),
            decl_extern_elephc_tokenizer_release(),
            decl_extern_elephc_tokenizer_name(),
            decl_fn_elephc_tokenizer_memory_limit(heap_size, ini_source),
            decl_fn_token_get_all(),
            decl_fn_token_name(),
            decl_class_phptoken(),
        ]
    })
}
