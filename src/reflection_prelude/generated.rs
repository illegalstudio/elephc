//! Purpose:
//! Rust AST builders for the Reflection classes and the functions they share.
//!
//! Called from:
//! - `crate::reflection_prelude::declarations()`.
//!
//! Key details:
//! - Generated from PHP source with `synthetic_class::transcribe`; no PHP text is parsed here.
//! - One helper per declaration keeps each builder frame small; the aggregator preserves
//!   declaration order.

use crate::parser::ast::*;
use crate::span::Span;
use crate::synthetic_class::*;

/// `__elephc_refl_x_blob` — transcribed from the PHP form.
fn decl_fn_elephc_refl_x_blob() -> Stmt {
    function("__elephc_refl_x_blob")
        .param("key", TypeExpr::Str)
        .keep_unread_params()
        .returns(TypeExpr::Str)
        .body(vec![
            s_return(e_str("")),
        ])
        .build()
}

/// `__elephc_refl_x_value` — transcribed from the PHP form.
fn decl_fn_elephc_refl_x_value() -> Stmt {
    function("__elephc_refl_x_value")
        .param("i", TypeExpr::Int)
        .keep_unread_params()
        .returns(t_mixed())
        .body(vec![
            s_return(e_null()),
        ])
        .build()
}

/// `__elephc_refl_x_get` — transcribed from the PHP form.
fn decl_fn_elephc_refl_x_get() -> Stmt {
    function("__elephc_refl_x_get")
        .param("c", TypeExpr::Int)
        .param("i", TypeExpr::Int)
        .param("o", t_mixed())
        .keep_unread_params()
        .returns(t_mixed())
        .body(vec![
            s_return(e_null()),
        ])
        .build()
}

/// `__elephc_refl_x_set` — transcribed from the PHP form.
fn decl_fn_elephc_refl_x_set() -> Stmt {
    function("__elephc_refl_x_set")
        .param("c", TypeExpr::Int)
        .param("i", TypeExpr::Int)
        .param("o", t_mixed())
        .param("v", t_mixed())
        .keep_unread_params()
        .returns(t_mixed())
        .body(vec![
            s_return(e_null()),
        ])
        .build()
}

/// `__elephc_refl_x_initialized` — transcribed from the PHP form.
fn decl_fn_elephc_refl_x_initialized() -> Stmt {
    function("__elephc_refl_x_initialized")
        .param("c", TypeExpr::Int)
        .param("i", TypeExpr::Int)
        .param("o", t_mixed())
        .keep_unread_params()
        .returns(t_mixed())
        .body(vec![
            s_return(e_null()),
        ])
        .build()
}

/// `__elephc_refl_x_callable` — transcribed from the PHP form.
fn decl_fn_elephc_refl_x_callable() -> Stmt {
    function("__elephc_refl_x_callable")
        .param("c", TypeExpr::Int)
        .param("i", TypeExpr::Int)
        .param("o", t_mixed())
        .keep_unread_params()
        .returns(t_mixed())
        .body(vec![
            s_return(e_null()),
        ])
        .build()
}

/// `__elephc_refl_op_alloc` — transcribed from the PHP form.
fn decl_fn_elephc_refl_op_alloc() -> Stmt {
    function("__elephc_refl_op_alloc")
        .param("name", TypeExpr::Str)
        .keep_unread_params()
        .returns(t_mixed())
        .body(vec![
            s_return(e_null()),
        ])
        .build()
}

/// `__elephc_refl_closure` — transcribed from the PHP form.
fn decl_fn_elephc_refl_closure() -> Stmt {
    function("__elephc_refl_closure")
        .param("f", t_mixed())
        .returns(t_class("Closure"))
        .body(vec![
            s_if(
                e_call("is_callable", vec![e_var("f")]),
                vec![
                    s_return(e_var("f")),
                ],
                vec![],
                None,
            ),
            s_throw(e_new("Error", vec![e_str("Method has no native implementation")])),
        ])
        .build()
}

/// `__elephc_refl_array` — transcribed from the PHP form.
fn decl_fn_elephc_refl_array() -> Stmt {
    function("__elephc_refl_array")
        .param("v", t_mixed())
        .returns(t_array())
        .body(vec![
            s_return(e_ternary(e_call("is_array", vec![e_var("v")]), e_var("v"), e_array(vec![]))),
        ])
        .build()
}

/// `__elephc_refl_class_of` — transcribed from the PHP form.
fn decl_fn_elephc_refl_class_of() -> Stmt {
    function("__elephc_refl_class_of")
        .param("v", t_mixed())
        .returns(TypeExpr::Str)
        .body(vec![
            s_return(e_ternary(e_call("is_object", vec![e_var("v")]), e_call("get_class", vec![e_var("v")]), e_cast(CastType::String, e_var("v")))),
        ])
        .build()
}

/// `__elephc_refl_record` — transcribed from the PHP form.
fn decl_fn_elephc_refl_record() -> Stmt {
    function("__elephc_refl_record")
        .param("key", TypeExpr::Str)
        .returns(t_mixed())
        .body(vec![
            s_static("cache", e_array(vec![])),
            s_if(
                e_call("array_key_exists", vec![e_var("key"), e_var("cache")]),
                vec![
                    s_return(e_index(e_var("cache"), e_var("key"))),
                ],
                vec![],
                None,
            ),
            s_assign("text", e_call("__elephc_refl_x_blob", vec![e_var("key")])),
            s_assign("record", e_ternary(e_binop(e_var("text"), BinOp::StrictEq, e_str("")), e_null(), e_call("unserialize", vec![e_var("text")]))),
            s_array_assign("cache", e_var("key"), e_var("record")),
            s_return(e_var("record")),
        ])
        .build()
}

/// `__elephc_refl_class_key` — transcribed from the PHP form.
fn decl_fn_elephc_refl_class_key() -> Stmt {
    function("__elephc_refl_class_key")
        .param("name", TypeExpr::Str)
        .returns(TypeExpr::Str)
        .body(vec![
            s_return(e_call("strtolower", vec![e_ternary(e_binop(e_binop(e_var("name"), BinOp::StrictNotEq, e_str("")), BinOp::And, e_binop(e_index(e_var("name"), e_int(0)), BinOp::StrictEq, e_str("\\"))), e_call("substr", vec![e_var("name"), e_int(1)]), e_var("name"))])),
        ])
        .build()
}

/// `__elephc_refl_class` — transcribed from the PHP form.
fn decl_fn_elephc_refl_class() -> Stmt {
    function("__elephc_refl_class")
        .param("name", TypeExpr::Str)
        .returns(t_mixed())
        .body(vec![
            s_return(e_call("__elephc_refl_record", vec![e_call("__elephc_refl_class_key", vec![e_var("name")])])),
        ])
        .build()
}

/// `__elephc_refl_need_class` — transcribed from the PHP form.
fn decl_fn_elephc_refl_need_class() -> Stmt {
    function("__elephc_refl_need_class")
        .param("name", TypeExpr::Str)
        .param("code", TypeExpr::Int)
        .returns(t_mixed())
        .body(vec![
            s_assign("record", e_call("__elephc_refl_class", vec![e_var("name")])),
            s_if(
                e_binop(e_var("record"), BinOp::StrictEq, e_null()),
                vec![
                    s_throw(e_new("ReflectionException", vec![e_binop(e_binop(e_str("Class \""), BinOp::Concat, e_var("name")), BinOp::Concat, e_str("\" does not exist")), e_var("code")])),
                ],
                vec![],
                None,
            ),
            s_return(e_var("record")),
        ])
        .build()
}

/// `__elephc_refl_file` — transcribed from the PHP form.
fn decl_fn_elephc_refl_file() -> Stmt {
    function("__elephc_refl_file")
        .param("record", t_mixed())
        .returns(t_mixed())
        .body(vec![
            s_if(
                e_not(e_call("isset", vec![e_index(e_var("record"), e_str("file"))])),
                vec![
                    s_return(e_bool(false)),
                ],
                vec![],
                None,
            ),
            s_assign("files", e_call("__elephc_refl_record", vec![e_str("files:")])),
            s_return(e_index(e_var("files"), e_index(e_var("record"), e_str("file")))),
        ])
        .build()
}

/// `__elephc_refl_methods` — transcribed from the PHP form.
fn decl_fn_elephc_refl_methods() -> Stmt {
    function("__elephc_refl_methods")
        .param("class", t_mixed())
        .returns(t_mixed())
        .body(vec![
            s_static("cache", e_array(vec![])),
            s_assign("id", e_index(e_var("class"), e_str("id"))),
            s_if(
                e_call("isset", vec![e_index(e_var("cache"), e_var("id"))]),
                vec![
                    s_return(e_index(e_var("cache"), e_var("id"))),
                ],
                vec![],
                None,
            ),
            s_assign("out", e_array(vec![])),
            s_assign("late", e_null_coalesce(e_index(e_var("class"), e_str("tm")), e_int(0))),
            s_foreach(e_null_coalesce(e_index(e_var("class"), e_str("m")), e_array(vec![])), Some("i"), "m", vec![
                s_if(
                    e_binop(e_binop(e_var("late"), BinOp::Gt, e_int(0)), BinOp::And, e_binop(e_var("i"), BinOp::StrictEq, e_binop(e_var("late"), BinOp::Sub, e_int(1)))),
                    vec![
                        s_foreach(e_call("__elephc_refl_methods", vec![e_call("__elephc_refl_class", vec![e_index(e_var("class"), e_str("parent"))])]), Some("key"), "entry", vec![
                            s_if(
                                e_not(e_call("isset", vec![e_index(e_var("out"), e_var("key"))])),
                                vec![
                                    s_array_assign("out", e_var("key"), e_var("entry")),
                                ],
                                vec![],
                                None,
                            ),
                        ]),
                    ],
                    vec![],
                    None,
                ),
                s_if(
                    e_not(e_call("isset", vec![e_index(e_var("m"), e_str("hook"))])),
                    vec![
                        s_array_assign("out", e_call("strtolower", vec![e_index(e_var("m"), e_str("n"))]), e_array(vec![e_index(e_var("class"), e_str("n")), e_var("i")])),
                    ],
                    vec![],
                    None,
                ),
            ]),
            s_foreach(e_call("__elephc_refl_bases", vec![e_var("class")]), None, "base", vec![
                s_assign("record", e_call("__elephc_refl_class", vec![e_var("base")])),
                s_if(
                    e_binop(e_var("record"), BinOp::StrictEq, e_null()),
                    vec![
                        s_continue(1),
                    ],
                    vec![],
                    None,
                ),
                s_foreach(e_call("__elephc_refl_methods", vec![e_var("record")]), Some("key"), "entry", vec![
                    s_if(
                        e_not(e_call("isset", vec![e_index(e_var("out"), e_var("key"))])),
                        vec![
                            s_array_assign("out", e_var("key"), e_var("entry")),
                        ],
                        vec![],
                        None,
                    ),
                ]),
            ]),
            s_array_assign("cache", e_var("id"), e_var("out")),
            s_return(e_var("out")),
        ])
        .build()
}

/// `__elephc_refl_properties` — transcribed from the PHP form.
fn decl_fn_elephc_refl_properties() -> Stmt {
    function("__elephc_refl_properties")
        .param("class", t_mixed())
        .returns(t_mixed())
        .body(vec![
            s_static("cache", e_array(vec![])),
            s_assign("id", e_index(e_var("class"), e_str("id"))),
            s_if(
                e_call("isset", vec![e_index(e_var("cache"), e_var("id"))]),
                vec![
                    s_return(e_index(e_var("cache"), e_var("id"))),
                ],
                vec![],
                None,
            ),
            s_assign("out", e_array(vec![])),
            s_if(
                e_call("isset", vec![e_index(e_var("class"), e_str("int")), e_index(e_var("class"), e_str("parent"))]),
                vec![
                    s_assign("out", e_call("__elephc_refl_properties", vec![e_call("__elephc_refl_class", vec![e_index(e_var("class"), e_str("parent"))])])),
                ],
                vec![],
                None,
            ),
            s_foreach(e_null_coalesce(e_index(e_var("class"), e_str("p")), e_array(vec![])), Some("i"), "p", vec![
                s_array_assign("out", e_index(e_var("p"), e_str("n")), e_array(vec![e_index(e_var("class"), e_str("n")), e_var("i")])),
            ]),
            s_foreach(e_call("__elephc_refl_bases", vec![e_var("class")]), None, "base", vec![
                s_assign("record", e_call("__elephc_refl_class", vec![e_var("base")])),
                s_if(
                    e_binop(e_var("record"), BinOp::StrictEq, e_null()),
                    vec![
                        s_continue(1),
                    ],
                    vec![],
                    None,
                ),
                s_foreach(e_call("__elephc_refl_properties", vec![e_var("record")]), Some("key"), "entry", vec![
                    s_if(
                        e_not(e_call("isset", vec![e_index(e_var("out"), e_var("key"))])),
                        vec![
                            s_array_assign("out", e_var("key"), e_var("entry")),
                        ],
                        vec![],
                        None,
                    ),
                ]),
            ]),
            s_array_assign("cache", e_var("id"), e_var("out")),
            s_return(e_var("out")),
        ])
        .build()
}

/// `__elephc_refl_constants` — transcribed from the PHP form.
fn decl_fn_elephc_refl_constants() -> Stmt {
    function("__elephc_refl_constants")
        .param("class", t_mixed())
        .returns(t_mixed())
        .body(vec![
            s_static("cache", e_array(vec![])),
            s_assign("id", e_index(e_var("class"), e_str("id"))),
            s_if(
                e_call("isset", vec![e_index(e_var("cache"), e_var("id"))]),
                vec![
                    s_return(e_index(e_var("cache"), e_var("id"))),
                ],
                vec![],
                None,
            ),
            s_assign("out", e_array(vec![])),
            s_if(
                e_call("isset", vec![e_index(e_var("class"), e_str("int")), e_index(e_var("class"), e_str("parent"))]),
                vec![
                    s_assign("out", e_call("__elephc_refl_constants", vec![e_call("__elephc_refl_class", vec![e_index(e_var("class"), e_str("parent"))])])),
                ],
                vec![],
                None,
            ),
            s_foreach(e_null_coalesce(e_index(e_var("class"), e_str("c")), e_array(vec![])), Some("name"), "c", vec![
                s_array_assign("out", e_var("name"), e_index(e_var("class"), e_str("n"))),
            ]),
            s_foreach(e_call("__elephc_refl_bases", vec![e_var("class")]), None, "base", vec![
                s_assign("record", e_call("__elephc_refl_class", vec![e_var("base")])),
                s_if(
                    e_binop(e_var("record"), BinOp::StrictEq, e_null()),
                    vec![
                        s_continue(1),
                    ],
                    vec![],
                    None,
                ),
                s_foreach(e_call("__elephc_refl_constants", vec![e_var("record")]), Some("name"), "owner", vec![
                    s_if(
                        e_call("isset", vec![e_index(e_var("out"), e_var("name"))]),
                        vec![
                            s_continue(1),
                        ],
                        vec![],
                        None,
                    ),
                    s_assign("source", e_call("__elephc_refl_class", vec![e_var("owner")])),
                    s_if(
                        e_binop(e_index(e_index(e_index(e_var("source"), e_str("c")), e_var("name")), e_str("flags")), BinOp::BitAnd, e_int(4)),
                        vec![
                            s_continue(1),
                        ],
                        vec![],
                        None,
                    ),
                    s_array_assign("out", e_var("name"), e_var("owner")),
                ]),
            ]),
            s_array_assign("cache", e_var("id"), e_var("out")),
            s_return(e_var("out")),
        ])
        .build()
}

/// `__elephc_refl_bases` — transcribed from the PHP form.
fn decl_fn_elephc_refl_bases() -> Stmt {
    function("__elephc_refl_bases")
        .param("class", t_mixed())
        .returns(t_mixed())
        .body(vec![
            s_assign("out", e_array(vec![])),
            s_if(
                e_call("isset", vec![e_index(e_var("class"), e_str("parent"))]),
                vec![
                    s_array_push("out", e_index(e_var("class"), e_str("parent"))),
                ],
                vec![],
                None,
            ),
            s_foreach(e_null_coalesce(e_index(e_var("class"), e_str("if")), e_array(vec![])), None, "name", vec![
                s_array_push("out", e_var("name")),
            ]),
            s_return(e_var("out")),
        ])
        .build()
}

/// `__elephc_refl_add_interfaces` — transcribed from the PHP form.
fn decl_fn_elephc_refl_add_interfaces() -> Stmt {
    function("__elephc_refl_add_interfaces")
        .param("out", t_array())
        .param("record", t_mixed())
        .returns(t_array())
        .body(vec![
            s_if(
                e_binop(e_var("record"), BinOp::StrictEq, e_null()),
                vec![
                    s_return(e_var("out")),
                ],
                vec![],
                None,
            ),
            s_foreach(e_call("array_reverse", vec![e_call("__elephc_refl_array", vec![e_call("__elephc_refl_interfaces", vec![e_var("record")])])]), None, "inner", vec![
                s_if(
                    e_not(e_call("in_array", vec![e_var("inner"), e_var("out"), e_bool(true)])),
                    vec![
                        s_array_push("out", e_var("inner")),
                    ],
                    vec![],
                    None,
                ),
            ]),
            s_return(e_var("out")),
        ])
        .build()
}

/// `__elephc_refl_interfaces` — transcribed from the PHP form.
fn decl_fn_elephc_refl_interfaces() -> Stmt {
    function("__elephc_refl_interfaces")
        .param("class", t_mixed())
        .returns(t_mixed())
        .body(vec![
            s_static("cache", e_array(vec![])),
            s_assign("id", e_index(e_var("class"), e_str("id"))),
            s_if(
                e_call("isset", vec![e_index(e_var("cache"), e_var("id"))]),
                vec![
                    s_return(e_index(e_var("cache"), e_var("id"))),
                ],
                vec![],
                None,
            ),
            s_if(
                e_call("isset", vec![e_index(e_var("class"), e_str("ia"))]),
                vec![
                    s_array_assign("cache", e_var("id"), e_index(e_var("class"), e_str("ia"))),
                    s_return(e_index(e_var("cache"), e_var("id"))),
                ],
                vec![],
                None,
            ),
            s_assign("out", e_array(vec![])),
            s_if(
                e_call("isset", vec![e_index(e_var("class"), e_str("parent"))]),
                vec![
                    s_assign("parent", e_call("__elephc_refl_class", vec![e_index(e_var("class"), e_str("parent"))])),
                    s_if(
                        e_binop(e_var("parent"), BinOp::StrictNotEq, e_null()),
                        vec![
                            s_assign("out", e_call("__elephc_refl_interfaces", vec![e_var("parent")])),
                        ],
                        vec![],
                        None,
                    ),
                ],
                vec![],
                None,
            ),
            s_assign("own", e_null_coalesce(e_index(e_var("class"), e_str("if")), e_array(vec![]))),
            s_foreach(e_null_coalesce(e_index(e_var("class"), e_str("m")), e_array(vec![])), None, "m", vec![
                s_if(
                    e_binop(e_binop(e_binop(e_call("strtolower", vec![e_index(e_var("m"), e_str("n"))]), BinOp::StrictEq, e_str("__tostring")), BinOp::And, e_binop(e_index(e_var("class"), e_str("kind")), BinOp::StrictNotEq, e_str("t"))), BinOp::And, e_binop(e_index(e_var("class"), e_str("n")), BinOp::StrictNotEq, e_str("Stringable"))),
                    vec![
                        s_if(
                            e_call("isset", vec![e_index(e_var("class"), e_str("int"))]),
                            vec![
                                s_expr(e_call("array_unshift", vec![e_var("own"), e_str("Stringable")])),
                            ],
                            vec![],
                            Some(vec![
                            s_array_push("own", e_str("Stringable")),
                        ]),
                        ),
                    ],
                    vec![],
                    None,
                ),
            ]),
            s_if(
                e_binop(e_var("own"), BinOp::StrictEq, e_array(vec![])),
                vec![
                    s_assign("out", e_call("array_reverse", vec![e_call("__elephc_refl_array", vec![e_var("out")])])),
                ],
                vec![],
                None,
            ),
            s_assign("internal", e_call("isset", vec![e_index(e_var("class"), e_str("int"))])),
            s_foreach(e_var("own"), None, "name", vec![
                s_assign("record", e_call("__elephc_refl_class", vec![e_var("name")])),
                s_assign("name", e_ternary(e_binop(e_var("record"), BinOp::StrictEq, e_null()), e_var("name"), e_index(e_var("record"), e_str("n")))),
                s_if(
                    e_not(e_call("in_array", vec![e_var("name"), e_var("out"), e_bool(true)])),
                    vec![
                        s_array_push("out", e_var("name")),
                    ],
                    vec![],
                    None,
                ),
                s_if(
                    e_var("internal"),
                    vec![
                        s_assign("out", e_call("__elephc_refl_add_interfaces", vec![e_var("out"), e_var("record")])),
                    ],
                    vec![],
                    None,
                ),
            ]),
            s_if(
                e_not(e_var("internal")),
                vec![
                    s_foreach(e_var("own"), None, "name", vec![
                        s_assign("out", e_call("__elephc_refl_add_interfaces", vec![e_var("out"), e_call("__elephc_refl_class", vec![e_var("name")])])),
                    ]),
                ],
                vec![],
                None,
            ),
            s_array_assign("cache", e_var("id"), e_var("out")),
            s_return(e_var("out")),
        ])
        .build()
}

/// `__elephc_refl_read` — transcribed from the PHP form.
fn decl_fn_elephc_refl_read() -> Stmt {
    function("__elephc_refl_read")
        .param("object", t_mixed())
        .param("name", TypeExpr::Str)
        .returns(t_mixed())
        .body(vec![
            s_return(e_dyn_prop(e_var("object"), e_var("name"))),
        ])
        .build()
}

/// `__elephc_refl_is_instance` — transcribed from the PHP form.
fn decl_fn_elephc_refl_is_instance() -> Stmt {
    function("__elephc_refl_is_instance")
        .param("object", t_mixed())
        .param("class", t_mixed())
        .returns(TypeExpr::Bool)
        .body(vec![
            s_return(e_binop(e_call("is_object", vec![e_var("object")]), BinOp::And, e_binop(e_binop(e_call("get_class", vec![e_var("object")]), BinOp::StrictEq, e_index(e_var("class"), e_str("n"))), BinOp::Or, e_call("is_a", vec![e_var("object"), e_index(e_var("class"), e_str("n"))])))),
        ])
        .build()
}

/// `__elephc_refl_is_a` — transcribed from the PHP form.
fn decl_fn_elephc_refl_is_a() -> Stmt {
    function("__elephc_refl_is_a")
        .param("class", t_mixed())
        .param("name", TypeExpr::Str)
        .returns(TypeExpr::Bool)
        .body(vec![
            s_assign("key", e_call("__elephc_refl_class_key", vec![e_var("name")])),
            s_assign("at", e_var("class")),
            s_while(e_binop(e_var("at"), BinOp::StrictNotEq, e_null()), vec![
                s_if(
                    e_binop(e_call("strtolower", vec![e_index(e_var("at"), e_str("n"))]), BinOp::StrictEq, e_var("key")),
                    vec![
                        s_return(e_bool(true)),
                    ],
                    vec![],
                    None,
                ),
                s_assign("at", e_ternary(e_call("isset", vec![e_index(e_var("at"), e_str("parent"))]), e_call("__elephc_refl_class", vec![e_index(e_var("at"), e_str("parent"))]), e_null())),
            ]),
            s_foreach(e_call("__elephc_refl_interfaces", vec![e_var("class")]), None, "interface", vec![
                s_if(
                    e_binop(e_call("strtolower", vec![e_var("interface")]), BinOp::StrictEq, e_var("key")),
                    vec![
                        s_return(e_bool(true)),
                    ],
                    vec![],
                    None,
                ),
            ]),
            s_return(e_bool(false)),
        ])
        .build()
}

/// `__elephc_refl_unclonable` — transcribed from the PHP form.
fn decl_fn_elephc_refl_unclonable() -> Stmt {
    function("__elephc_refl_unclonable")
        .param("o", t_class("object"))
        .returns(TypeExpr::Void)
        .body(vec![
            s_throw(e_new("Error", vec![e_binop(e_str("Trying to clone an uncloneable object of class "), BinOp::Concat, e_call("get_class", vec![e_var("o")]))])),
        ])
        .build()
}

/// `__elephc_refl_format` — transcribed from the PHP form.
fn decl_fn_elephc_refl_format() -> Stmt {
    function("__elephc_refl_format")
        .param("v", t_mixed())
        .returns(TypeExpr::Str)
        .body(vec![
            s_if(
                e_binop(e_var("v"), BinOp::StrictEq, e_null()),
                vec![
                    s_return(e_str("NULL")),
                ],
                vec![],
                None,
            ),
            s_if(
                e_binop(e_var("v"), BinOp::StrictEq, e_bool(true)),
                vec![
                    s_return(e_str("true")),
                ],
                vec![],
                None,
            ),
            s_if(
                e_binop(e_var("v"), BinOp::StrictEq, e_bool(false)),
                vec![
                    s_return(e_str("false")),
                ],
                vec![],
                None,
            ),
            s_if(
                e_call("is_string", vec![e_var("v")]),
                vec![
                    s_return(e_binop(e_binop(e_str("'"), BinOp::Concat, e_call("__elephc_refl_escape", vec![e_var("v")])), BinOp::Concat, e_str("'"))),
                ],
                vec![],
                None,
            ),
            s_if(
                e_call("is_float", vec![e_var("v")]),
                vec![
                    s_return(e_call("__elephc_refl_float", vec![e_var("v"), e_bool(true)])),
                ],
                vec![],
                None,
            ),
            s_if(
                e_call("is_int", vec![e_var("v")]),
                vec![
                    s_return(e_cast(CastType::String, e_var("v"))),
                ],
                vec![],
                None,
            ),
            s_if(
                e_call("is_array", vec![e_var("v")]),
                vec![
                    s_assign("list", e_call("array_is_list", vec![e_var("v")])),
                    s_assign("out", e_str("")),
                    s_foreach(e_var("v"), Some("k"), "item", vec![
                        s_if(
                            e_binop(e_var("out"), BinOp::StrictNotEq, e_str("")),
                            vec![
                                s_assign("out", e_binop(e_var("out"), BinOp::Concat, e_str(", "))),
                            ],
                            vec![],
                            None,
                        ),
                        s_if(
                            e_not(e_var("list")),
                            vec![
                                s_assign("out", e_binop(e_var("out"), BinOp::Concat, e_binop(e_ternary(e_call("is_string", vec![e_var("k")]), e_binop(e_binop(e_str("'"), BinOp::Concat, e_call("__elephc_refl_escape", vec![e_var("k")])), BinOp::Concat, e_str("'")), e_var("k")), BinOp::Concat, e_str(" => ")))),
                            ],
                            vec![],
                            None,
                        ),
                        s_assign("out", e_binop(e_var("out"), BinOp::Concat, e_call("__elephc_refl_format", vec![e_var("item")]))),
                    ]),
                    s_return(e_binop(e_binop(e_str("["), BinOp::Concat, e_var("out")), BinOp::Concat, e_str("]"))),
                ],
                vec![],
                None,
            ),
            s_if(
                e_call("is_object", vec![e_var("v")]),
                vec![
                    s_if(
                        e_instance_of(e_var("v"), "UnitEnum"),
                        vec![
                            s_return(e_binop(e_binop(e_call("get_class", vec![e_var("v")]), BinOp::Concat, e_str("::")), BinOp::Concat, e_prop(e_var("v"), "name"))),
                        ],
                        vec![],
                        None,
                    ),
                    s_return(e_binop(e_binop(e_str("object("), BinOp::Concat, e_call("get_class", vec![e_var("v")])), BinOp::Concat, e_str(")"))),
                ],
                vec![],
                None,
            ),
            s_return(e_str("")),
        ])
        .build()
}

/// `__elephc_refl_escape` — transcribed from the PHP form.
fn decl_fn_elephc_refl_escape() -> Stmt {
    function("__elephc_refl_escape")
        .param("s", TypeExpr::Str)
        .returns(TypeExpr::Str)
        .body(vec![
            s_assign("out", e_str("")),
            s_assign("n", e_call("strlen", vec![e_var("s")])),
            s_for(Some(s_assign("i", e_int(0))), Some(e_binop(e_var("i"), BinOp::Lt, e_var("n"))), Some(s_expr(e_post_inc("i"))), vec![
                s_assign("b", e_call("ord", vec![e_index(e_var("s"), e_var("i"))])),
                s_if(
                    e_binop(e_binop(e_binop(e_var("b"), BinOp::GtEq, e_int(32)), BinOp::And, e_binop(e_var("b"), BinOp::Lt, e_int(127))), BinOp::And, e_binop(e_var("b"), BinOp::StrictNotEq, e_int(92))),
                    vec![
                        s_assign("out", e_binop(e_var("out"), BinOp::Concat, e_index(e_var("s"), e_var("i")))),
                        s_continue(1),
                    ],
                    vec![],
                    None,
                ),
                s_if(
                    e_binop(e_var("b"), BinOp::StrictEq, e_int(10)),
                    vec![
                        s_assign("out", e_binop(e_var("out"), BinOp::Concat, e_str("\\n"))),
                    ],
                    vec![
                    (e_binop(e_var("b"), BinOp::StrictEq, e_int(13)), vec![
                        s_assign("out", e_binop(e_var("out"), BinOp::Concat, e_str("\\r"))),
                    ]),
                    (e_binop(e_var("b"), BinOp::StrictEq, e_int(9)), vec![
                        s_assign("out", e_binop(e_var("out"), BinOp::Concat, e_str("\\t"))),
                    ]),
                    (e_binop(e_var("b"), BinOp::StrictEq, e_int(12)), vec![
                        s_assign("out", e_binop(e_var("out"), BinOp::Concat, e_str("\\f"))),
                    ]),
                    (e_binop(e_var("b"), BinOp::StrictEq, e_int(11)), vec![
                        s_assign("out", e_binop(e_var("out"), BinOp::Concat, e_str("\\v"))),
                    ]),
                    (e_binop(e_var("b"), BinOp::StrictEq, e_int(92)), vec![
                        s_assign("out", e_binop(e_var("out"), BinOp::Concat, e_str("\\\\"))),
                    ]),
                    (e_binop(e_var("b"), BinOp::StrictEq, e_int(27)), vec![
                        s_assign("out", e_binop(e_var("out"), BinOp::Concat, e_str("\\e"))),
                    ]),
                ],
                    Some(vec![
                    s_assign("out", e_binop(e_var("out"), BinOp::Concat, e_binop(e_str("\\x"), BinOp::Concat, e_call("strtoupper", vec![e_call("str_pad", vec![e_call("dechex", vec![e_var("b")]), e_int(2), e_str("0"), e_const("STR_PAD_LEFT")])])))),
                ]),
                ),
            ]),
            s_return(e_var("out")),
        ])
        .build()
}

/// `__elephc_refl_float` — transcribed from the PHP form.
fn decl_fn_elephc_refl_float() -> Stmt {
    function("__elephc_refl_float")
        .param("v", TypeExpr::Float)
        .param("zero", TypeExpr::Bool)
        .returns(TypeExpr::Str)
        .body(vec![
            s_if(
                e_call("is_nan", vec![e_var("v")]),
                vec![
                    s_return(e_str("NAN")),
                ],
                vec![],
                None,
            ),
            s_assign("text", e_cast(CastType::String, e_var("v"))),
            s_if(
                e_binop(e_binop(e_var("zero"), BinOp::And, e_call("is_finite", vec![e_var("v")])), BinOp::And, e_binop(e_call("strpbrk", vec![e_var("text"), e_str(".eE")]), BinOp::StrictEq, e_bool(false))),
                vec![
                    s_assign("text", e_binop(e_var("text"), BinOp::Concat, e_str(".0"))),
                ],
                vec![],
                None,
            ),
            s_return(e_var("text")),
        ])
        .build()
}

/// `__elephc_refl_text` — transcribed from the PHP form.
fn decl_fn_elephc_refl_text() -> Stmt {
    function("__elephc_refl_text")
        .param("v", t_mixed())
        .returns(TypeExpr::Str)
        .body(vec![
            s_if(
                e_call("is_array", vec![e_var("v")]),
                vec![
                    s_return(e_str("Array")),
                ],
                vec![],
                None,
            ),
            s_if(
                e_call("is_object", vec![e_var("v")]),
                vec![
                    s_return(e_str("Object")),
                ],
                vec![],
                None,
            ),
            s_if(
                e_call("is_float", vec![e_var("v")]),
                vec![
                    s_return(e_call("__elephc_refl_float", vec![e_var("v"), e_bool(false)])),
                ],
                vec![],
                None,
            ),
            s_return(e_cast(CastType::String, e_var("v"))),
        ])
        .build()
}

/// `__elephc_refl_type_name` — transcribed from the PHP form.
fn decl_fn_elephc_refl_type_name() -> Stmt {
    function("__elephc_refl_type_name")
        .param("v", t_mixed())
        .returns(TypeExpr::Str)
        .body(vec![
            s_if(
                e_call("is_int", vec![e_var("v")]),
                vec![
                    s_return(e_str("int")),
                ],
                vec![],
                None,
            ),
            s_if(
                e_call("is_string", vec![e_var("v")]),
                vec![
                    s_return(e_str("string")),
                ],
                vec![],
                None,
            ),
            s_if(
                e_call("is_bool", vec![e_var("v")]),
                vec![
                    s_return(e_str("bool")),
                ],
                vec![],
                None,
            ),
            s_if(
                e_call("is_float", vec![e_var("v")]),
                vec![
                    s_return(e_str("float")),
                ],
                vec![],
                None,
            ),
            s_if(
                e_call("is_array", vec![e_var("v")]),
                vec![
                    s_return(e_str("array")),
                ],
                vec![],
                None,
            ),
            s_if(
                e_call("is_object", vec![e_var("v")]),
                vec![
                    s_return(e_str("object")),
                ],
                vec![],
                None,
            ),
            s_return(e_str("null")),
        ])
        .build()
}

/// `__elephc_refl_visibility` — transcribed from the PHP form.
fn decl_fn_elephc_refl_visibility() -> Stmt {
    function("__elephc_refl_visibility")
        .param("flags", TypeExpr::Int)
        .returns(TypeExpr::Str)
        .body(vec![
            s_return(e_ternary(e_binop(e_binop(e_var("flags"), BinOp::BitAnd, e_int(1)), BinOp::StrictNotEq, e_int(0)), e_str("public"), e_ternary(e_binop(e_binop(e_var("flags"), BinOp::BitAnd, e_int(4)), BinOp::StrictNotEq, e_int(0)), e_str("private"), e_str("protected")))),
        ])
        .build()
}

/// `__elephc_refl_indent_doc` — transcribed from the PHP form.
fn decl_fn_elephc_refl_indent_doc() -> Stmt {
    function("__elephc_refl_indent_doc")
        .param("record", t_mixed())
        .param("indent", TypeExpr::Str)
        .returns(TypeExpr::Str)
        .body(vec![
            s_return(e_ternary(e_call("isset", vec![e_index(e_var("record"), e_str("doc"))]), e_binop(e_binop(e_var("indent"), BinOp::Concat, e_index(e_var("record"), e_str("doc"))), BinOp::Concat, e_str("\n")), e_str(""))),
        ])
        .build()
}

/// `Reflection` — transcribed from the PHP form.
fn decl_class_reflection() -> Stmt {
    class("Reflection")
        .method(
            method("getModifierNames")
                .static_()
                .param("modifiers", TypeExpr::Int)
                .returns(t_array())
                .body(vec![
                    s_assign("out", e_array(vec![])),
                    s_if(
                        e_binop(e_var("modifiers"), BinOp::BitAnd, e_int(64)),
                        vec![
                            s_array_push("out", e_str("abstract")),
                        ],
                        vec![],
                        None,
                    ),
                    s_if(
                        e_binop(e_var("modifiers"), BinOp::BitAnd, e_int(32)),
                        vec![
                            s_array_push("out", e_str("final")),
                        ],
                        vec![],
                        None,
                    ),
                    s_if(
                        e_binop(e_var("modifiers"), BinOp::BitAnd, e_int(1)),
                        vec![
                            s_array_push("out", e_str("public")),
                        ],
                        vec![
                        (e_binop(e_var("modifiers"), BinOp::BitAnd, e_int(4)), vec![
                            s_array_push("out", e_str("private")),
                        ]),
                        (e_binop(e_var("modifiers"), BinOp::BitAnd, e_int(2)), vec![
                            s_array_push("out", e_str("protected")),
                        ]),
                    ],
                        None,
                    ),
                    s_if(
                        e_binop(e_var("modifiers"), BinOp::BitAnd, e_int(16)),
                        vec![
                            s_array_push("out", e_str("static")),
                        ],
                        vec![],
                        None,
                    ),
                    s_if(
                        e_binop(e_var("modifiers"), BinOp::BitAnd, e_int(65664)),
                        vec![
                            s_array_push("out", e_str("readonly")),
                        ],
                        vec![],
                        None,
                    ),
                    s_if(
                        e_binop(e_var("modifiers"), BinOp::BitAnd, e_int(512)),
                        vec![
                            s_array_push("out", e_str("virtual")),
                        ],
                        vec![],
                        None,
                    ),
                    s_if(
                        e_binop(e_var("modifiers"), BinOp::BitAnd, e_int(4096)),
                        vec![
                            s_array_push("out", e_str("private(set)")),
                        ],
                        vec![
                        (e_binop(e_var("modifiers"), BinOp::BitAnd, e_int(2048)), vec![
                            s_array_push("out", e_str("protected(set)")),
                        ]),
                    ],
                        None,
                    ),
                    s_return(e_var("out")),
                ]),
        )
        .build()
}

/// `__elephc_refl_type` — transcribed from the PHP form.
fn decl_fn_elephc_refl_type() -> Stmt {
    function("__elephc_refl_type")
        .param("text", t_nullable(TypeExpr::Str))
        .returns(t_nullable(t_class("ReflectionType")))
        .body(vec![
            s_if(
                e_binop(e_var("text"), BinOp::StrictEq, e_null()),
                vec![
                    s_return(e_null()),
                ],
                vec![],
                None,
            ),
            s_assign("members", e_call("__elephc_refl_type_members", vec![e_var("text")])),
            s_assign("kind", e_str("ReflectionNamedType")),
            s_if(
                e_binop(e_call("count", vec![e_var("members")]), BinOp::Gt, e_int(1)),
                vec![
                    s_assign("kind", e_str("ReflectionUnionType")),
                ],
                vec![
                (e_binop(e_call("strpos", vec![e_var("text"), e_str("&")]), BinOp::StrictNotEq, e_bool(false)), vec![
                    s_assign("kind", e_str("ReflectionIntersectionType")),
                ]),
            ],
                None,
            ),
            s_if(
                e_binop(e_var("kind"), BinOp::StrictEq, e_str("ReflectionUnionType")),
                vec![
                    s_assign("union", e_new("ReflectionUnionType", vec![])),
                    s_expr(e_method_call(e_var("union"), "__elephc_set", vec![e_var("text")])),
                    s_return(e_var("union")),
                ],
                vec![],
                None,
            ),
            s_if(
                e_binop(e_var("kind"), BinOp::StrictEq, e_str("ReflectionIntersectionType")),
                vec![
                    s_assign("both", e_new("ReflectionIntersectionType", vec![])),
                    s_expr(e_method_call(e_var("both"), "__elephc_set", vec![e_var("text")])),
                    s_return(e_var("both")),
                ],
                vec![],
                None,
            ),
            s_assign("named", e_new("ReflectionNamedType", vec![])),
            s_expr(e_method_call(e_var("named"), "__elephc_set", vec![e_var("text")])),
            s_return(e_var("named")),
        ])
        .build()
}

/// `__elephc_refl_type_members` — transcribed from the PHP form.
fn decl_fn_elephc_refl_type_members() -> Stmt {
    function("__elephc_refl_type_members")
        .param("text", TypeExpr::Str)
        .returns(t_array())
        .body(vec![
            s_assign("out", e_array(vec![])),
            s_assign("depth", e_int(0)),
            s_assign("part", e_str("")),
            s_assign("n", e_call("strlen", vec![e_var("text")])),
            s_for(Some(s_assign("i", e_int(0))), Some(e_binop(e_var("i"), BinOp::Lt, e_var("n"))), Some(s_expr(e_post_inc("i"))), vec![
                s_assign("c", e_index(e_var("text"), e_var("i"))),
                s_if(
                    e_binop(e_var("c"), BinOp::StrictEq, e_str("(")),
                    vec![
                        s_expr(e_post_inc("depth")),
                        s_continue(1),
                    ],
                    vec![],
                    None,
                ),
                s_if(
                    e_binop(e_var("c"), BinOp::StrictEq, e_str(")")),
                    vec![
                        s_expr(e_post_dec("depth")),
                        s_continue(1),
                    ],
                    vec![],
                    None,
                ),
                s_if(
                    e_binop(e_binop(e_var("c"), BinOp::StrictEq, e_str("|")), BinOp::And, e_binop(e_var("depth"), BinOp::StrictEq, e_int(0))),
                    vec![
                        s_array_push("out", e_var("part")),
                        s_assign("part", e_str("")),
                        s_continue(1),
                    ],
                    vec![],
                    None,
                ),
                s_assign("part", e_binop(e_var("part"), BinOp::Concat, e_var("c"))),
            ]),
            s_array_push("out", e_var("part")),
            s_if(
                e_binop(e_call("count", vec![e_var("out")]), BinOp::Gt, e_int(1)),
                vec![
                    s_assign("at", e_call("array_search", vec![e_str("iterable"), e_var("out"), e_bool(true)])),
                    s_if(
                        e_binop(e_var("at"), BinOp::StrictNotEq, e_bool(false)),
                        vec![
                            s_return(e_call("__elephc_refl_type_members", vec![e_call("__elephc_refl_dump_type", vec![e_var("text")])])),
                        ],
                        vec![],
                        None,
                    ),
                ],
                vec![],
                None,
            ),
            s_return(e_var("out")),
        ])
        .build()
}

/// `__elephc_refl_dump_type` — transcribed from the PHP form.
fn decl_fn_elephc_refl_dump_type() -> Stmt {
    function("__elephc_refl_dump_type")
        .param("text", TypeExpr::Str)
        .returns(TypeExpr::Str)
        .body(vec![
            s_if(
                e_binop(e_call("strpos", vec![e_var("text"), e_str("iterable")]), BinOp::StrictEq, e_bool(false)),
                vec![
                    s_return(e_var("text")),
                ],
                vec![],
                None,
            ),
            s_if(
                e_binop(e_var("text"), BinOp::StrictEq, e_str("iterable")),
                vec![
                    s_return(e_str("Traversable|array")),
                ],
                vec![],
                None,
            ),
            s_if(
                e_binop(e_var("text"), BinOp::StrictEq, e_str("?iterable")),
                vec![
                    s_return(e_str("Traversable|array|null")),
                ],
                vec![],
                None,
            ),
            s_assign("classes", e_array(vec![])),
            s_assign("words", e_array(vec![])),
            s_foreach(e_call("explode", vec![e_str("|"), e_var("text")]), None, "part", vec![
                s_if(
                    e_binop(e_var("part"), BinOp::StrictEq, e_str("iterable")),
                    vec![
                        s_array_push("classes", e_str("Traversable")),
                        s_array_push("words", e_str("array")),
                    ],
                    vec![
                    (e_call("in_array", vec![e_var("part"), e_array(vec![e_str("static"), e_str("callable"), e_str("object"), e_str("array"), e_str("string"), e_str("int"), e_str("float"), e_str("bool"), e_str("false"), e_str("true"), e_str("null")]), e_bool(true)]), vec![
                        s_array_push("words", e_var("part")),
                    ]),
                ],
                    Some(vec![
                    s_array_push("classes", e_var("part")),
                ]),
                ),
            ]),
            s_assign("out", e_var("classes")),
            s_foreach(e_array(vec![e_str("static"), e_str("callable"), e_str("object"), e_str("array"), e_str("string"), e_str("int"), e_str("float"), e_str("bool"), e_str("false"), e_str("true"), e_str("null")]), None, "word", vec![
                s_if(
                    e_call("in_array", vec![e_var("word"), e_var("words"), e_bool(true)]),
                    vec![
                        s_array_push("out", e_var("word")),
                    ],
                    vec![],
                    None,
                ),
            ]),
            s_return(e_call("implode", vec![e_str("|"), e_var("out")])),
        ])
        .build()
}

/// `ReflectionType` — transcribed from the PHP form.
fn decl_class_reflectiontype() -> Stmt {
    class("ReflectionType")
        .abstract_()
        .implements("Stringable")
        .protected_prop("__t", TypeExpr::Str, Some(e_str("")))
        .method(
            method("__elephc_set")
                .param("text", TypeExpr::Str)
                .returns(TypeExpr::Void)
                .body(vec![
                    s_prop_assign(e_this(), "__t", e_var("text")),
                ]),
        )
        .method(
            method("__clone")
                .private()
                .returns(TypeExpr::Void),
        )
        .method(
            method("allowsNull")
                .returns(TypeExpr::Bool)
                .body(vec![
                    s_assign("t", e_this_prop("__t")),
                    s_return(e_binop(e_binop(e_binop(e_binop(e_index(e_var("t"), e_int(0)), BinOp::StrictEq, e_str("?")), BinOp::Or, e_binop(e_var("t"), BinOp::StrictEq, e_str("mixed"))), BinOp::Or, e_binop(e_var("t"), BinOp::StrictEq, e_str("null"))), BinOp::Or, e_call("str_ends_with", vec![e_var("t"), e_str("|null")]))),
                ]),
        )
        .method(
            method("__toString")
                .returns(TypeExpr::Str)
                .body(vec![
                    s_return(e_this_prop("__t")),
                ]),
        )
        .build()
}

/// `ReflectionNamedType` — transcribed from the PHP form.
fn decl_class_reflectionnamedtype() -> Stmt {
    class("ReflectionNamedType")
        .extends("ReflectionType")
        .method(
            method("getName")
                .returns(TypeExpr::Str)
                .body(vec![
                    s_return(e_ternary(e_binop(e_index(e_this_prop("__t"), e_int(0)), BinOp::StrictEq, e_str("?")), e_call("substr", vec![e_this_prop("__t"), e_int(1)]), e_this_prop("__t"))),
                ]),
        )
        .method(
            method("isBuiltin")
                .returns(TypeExpr::Bool)
                .body(vec![
                    s_return(e_call("in_array", vec![e_method_call(e_this(), "getName", vec![]), e_array(vec![e_str("int"), e_str("float"), e_str("string"), e_str("bool"), e_str("false"), e_str("true"), e_str("array"), e_str("iterable"), e_str("callable"), e_str("object"), e_str("mixed"), e_str("void"), e_str("never"), e_str("null")]), e_bool(true)])),
                ]),
        )
        .build()
}

/// `ReflectionUnionType` — transcribed from the PHP form.
fn decl_class_reflectionuniontype() -> Stmt {
    class("ReflectionUnionType")
        .extends("ReflectionType")
        .method(
            method("__toString")
                .returns(TypeExpr::Str)
                .body(vec![
                    s_return(e_call("__elephc_refl_dump_type", vec![e_this_prop("__t")])),
                ]),
        )
        .method(
            method("getTypes")
                .returns(t_array())
                .body(vec![
                    s_assign("out", e_array(vec![])),
                    s_foreach(e_call("__elephc_refl_type_members", vec![e_this_prop("__t")]), None, "member", vec![
                        s_array_push("out", e_call("__elephc_refl_type", vec![e_var("member")])),
                    ]),
                    s_return(e_var("out")),
                ]),
        )
        .build()
}

/// `ReflectionIntersectionType` — transcribed from the PHP form.
fn decl_class_reflectionintersectiontype() -> Stmt {
    class("ReflectionIntersectionType")
        .extends("ReflectionType")
        .method(
            method("getTypes")
                .returns(t_array())
                .body(vec![
                    s_assign("out", e_array(vec![])),
                    s_foreach(e_call("explode", vec![e_str("&"), e_this_prop("__t")]), None, "member", vec![
                        s_array_push("out", e_call("__elephc_refl_type", vec![e_var("member")])),
                    ]),
                    s_return(e_var("out")),
                ]),
        )
        .build()
}

/// `__elephc_refl_attributes` — transcribed from the PHP form.
fn decl_fn_elephc_refl_attributes() -> Stmt {
    function("__elephc_refl_attributes")
        .param("list", t_mixed())
        .param("target", TypeExpr::Int)
        .param("name", t_nullable(TypeExpr::Str))
        .param("flags", TypeExpr::Int)
        .returns(t_array())
        .body(vec![
            s_if(
                e_binop(e_var("flags"), BinOp::StrictEq, e_int(9223372036854775806)),
                vec![
                    s_if(
                        e_binop(e_const("PHP_VERSION_ID"), BinOp::GtEq, e_int(80100)),
                        vec![
                            s_expr(e_call("__elephc_builtin_deprecated", vec![e_binop(e_call("__elephc_refl_attribute_owner", vec![e_var("target")]), BinOp::Concat, e_str("::getAttributes(): Passing null to parameter #2 ($flags) of type int is deprecated"))])),
                        ],
                        vec![],
                        None,
                    ),
                    s_assign("flags", e_int(0)),
                ],
                vec![],
                None,
            ),
            s_if(
                e_binop(e_var("flags"), BinOp::BitAnd, e_neg(e_int(3))),
                vec![
                    s_throw(e_new("ValueError", vec![e_binop(e_call("__elephc_refl_attribute_owner", vec![e_var("target")]), BinOp::Concat, e_str("::getAttributes(): Argument #2 ($flags) must be a valid attribute filter flag"))])),
                ],
                vec![],
                None,
            ),
            s_assign("key", e_ternary(e_binop(e_var("name"), BinOp::StrictEq, e_null()), e_str(""), e_call("strtolower", vec![e_var("name")]))),
            s_if(
                e_binop(e_binop(e_var("name"), BinOp::StrictNotEq, e_null()), BinOp::And, e_binop(e_var("flags"), BinOp::BitAnd, e_int(2))),
                vec![
                    s_if(
                        e_binop(e_call("__elephc_refl_class", vec![e_var("name")]), BinOp::StrictEq, e_null()),
                        vec![
                            s_throw(e_new("Error", vec![e_binop(e_binop(e_str("Class \""), BinOp::Concat, e_var("name")), BinOp::Concat, e_str("\" not found"))])),
                        ],
                        vec![],
                        None,
                    ),
                ],
                vec![],
                None,
            ),
            s_assign("out", e_array(vec![])),
            s_assign("list", e_null_coalesce(e_var("list"), e_array(vec![]))),
            s_foreach(e_var("list"), None, "item", vec![
                s_assign("own", e_call("strtolower", vec![e_index(e_var("item"), e_int(0))])),
                s_if(
                    e_binop(e_var("name"), BinOp::StrictNotEq, e_null()),
                    vec![
                        s_if(
                            e_binop(e_var("flags"), BinOp::BitAnd, e_int(2)),
                            vec![
                                s_assign("class", e_call("__elephc_refl_class", vec![e_var("own")])),
                                s_if(
                                    e_binop(e_binop(e_var("class"), BinOp::StrictEq, e_null()), BinOp::Or, e_not(e_call("__elephc_refl_is_a", vec![e_var("class"), e_var("name")]))),
                                    vec![
                                        s_continue(1),
                                    ],
                                    vec![],
                                    None,
                                ),
                            ],
                            vec![
                            (e_binop(e_var("own"), BinOp::StrictNotEq, e_var("key")), vec![
                                s_continue(1),
                            ]),
                        ],
                            None,
                        ),
                    ],
                    vec![],
                    None,
                ),
                s_assign("repeated", e_int(0)),
                s_foreach(e_var("list"), None, "other", vec![
                    s_if(
                        e_binop(e_call("strtolower", vec![e_index(e_var("other"), e_int(0))]), BinOp::StrictEq, e_var("own")),
                        vec![
                            s_expr(e_post_inc("repeated")),
                        ],
                        vec![],
                        None,
                    ),
                ]),
                s_array_push("out", e_static_call("ReflectionAttribute", "__elephc_make", vec![e_var("item"), e_var("target"), e_binop(e_var("repeated"), BinOp::Gt, e_int(1))])),
            ]),
            s_return(e_var("out")),
        ])
        .build()
}

/// `__elephc_refl_class_attributes` — transcribed from the PHP form.
fn decl_fn_elephc_refl_class_attributes() -> Stmt {
    function("__elephc_refl_class_attributes")
        .param("class_name", TypeExpr::Str)
        .returns(t_array())
        .body(vec![
            s_return(e_call("__elephc_refl_attributes", vec![e_null_coalesce(e_index(e_call("__elephc_refl_class", vec![e_var("class_name")]), e_str("attr")), e_null()), e_int(1), e_null(), e_int(0)])),
        ])
        .build()
}

/// `__elephc_refl_attribute_owner` — transcribed from the PHP form.
fn decl_fn_elephc_refl_attribute_owner() -> Stmt {
    function("__elephc_refl_attribute_owner")
        .param("target", TypeExpr::Int)
        .returns(TypeExpr::Str)
        .body(vec![
            s_return(e_match(e_var("target"), vec![(vec![e_int(2), e_int(4)], e_str("ReflectionFunctionAbstract")), (vec![e_int(8)], e_str("ReflectionProperty")), (vec![e_int(16)], e_str("ReflectionClassConstant")), (vec![e_int(32)], e_str("ReflectionParameter")), (vec![e_int(64)], e_str("ReflectionConstant"))], Some(e_str("ReflectionClass")))),
        ])
        .build()
}

/// `__elephc_refl_targets` — transcribed from the PHP form.
fn decl_fn_elephc_refl_targets() -> Stmt {
    function("__elephc_refl_targets")
        .param("flags", TypeExpr::Int)
        .returns(TypeExpr::Str)
        .body(vec![
            s_assign("out", e_array(vec![])),
            s_foreach(e_array(vec![e_str("class"), e_str("function"), e_str("method"), e_str("property"), e_str("class constant"), e_str("parameter"), e_str("constant")]), Some("i"), "name", vec![
                s_if(
                    e_binop(e_var("flags"), BinOp::BitAnd, e_binop(e_int(1), BinOp::ShiftLeft, e_var("i"))),
                    vec![
                        s_array_push("out", e_var("name")),
                    ],
                    vec![],
                    None,
                ),
            ]),
            s_return(e_call("implode", vec![e_str(", "), e_var("out")])),
        ])
        .build()
}

/// `ReflectionAttribute` — transcribed from the PHP form.
fn decl_class_reflectionattribute() -> Stmt {
    class("ReflectionAttribute")
        .implements("Stringable")
        .implements("Reflector")
        .constant("IS_INSTANCEOF", e_int(2))
        .constant_type(TypeExpr::Int)
        .prop("name", TypeExpr::Str, None)
        .protected_prop("__name", TypeExpr::Str, None)
        .protected_prop("__v", TypeExpr::Int, Some(e_neg(e_int(1))))
        .protected_prop("__w", TypeExpr::Int, Some(e_neg(e_int(1))))
        .protected_prop("__target", TypeExpr::Int, Some(e_int(0)))
        .protected_prop("__site", TypeExpr::Int, Some(e_int(0)))
        .protected_prop("__repeated", TypeExpr::Bool, Some(e_bool(false)))
        .protected_prop("__texts", t_mixed(), Some(e_null()))
        .method(
            method("__construct")
                .private(),
        )
        .method(
            method("__clone")
                .private()
                .returns(TypeExpr::Void),
        )
        .method(
            method("__elephc_make")
                .static_()
                .param("item", t_array())
                .param("target", TypeExpr::Int)
                .param("repeated", TypeExpr::Bool)
                .returns(t_class("ReflectionAttribute"))
                .body(vec![
                    s_assign("a", e_new("ReflectionAttribute", vec![])),
                    s_prop_assign(e_var("a"), "__name", e_index(e_var("item"), e_int(0))),
                    s_prop_assign(e_var("a"), "name", e_index(e_var("item"), e_int(0))),
                    s_prop_assign(e_var("a"), "__site", e_index(e_var("item"), e_int(1))),
                    s_prop_assign(e_var("a"), "__v", e_null_coalesce(e_index(e_var("item"), e_int(2)), e_neg(e_int(1)))),
                    s_prop_assign(e_var("a"), "__target", e_var("target")),
                    s_prop_assign(e_var("a"), "__repeated", e_var("repeated")),
                    s_prop_assign(e_var("a"), "__texts", e_null_coalesce(e_index(e_var("item"), e_int(3)), e_null())),
                    s_prop_assign(e_var("a"), "__w", e_null_coalesce(e_index(e_var("item"), e_int(4)), e_neg(e_int(1)))),
                    s_return(e_var("a")),
                ]),
        )
        .method(
            method("getName")
                .returns(TypeExpr::Str)
                .body(vec![
                    s_return(e_this_prop("__name")),
                ]),
        )
        .method(
            method("getTarget")
                .returns(TypeExpr::Int)
                .body(vec![
                    s_return(e_this_prop("__target")),
                ]),
        )
        .method(
            method("isRepeated")
                .returns(TypeExpr::Bool)
                .body(vec![
                    s_return(e_this_prop("__repeated")),
                ]),
        )
        .method(
            method("getArguments")
                .returns(t_array())
                .body(vec![
                    s_assign("args", e_ternary(e_binop(e_this_prop("__v"), BinOp::Lt, e_int(0)), e_array(vec![]), e_call("__elephc_refl_x_value", vec![e_this_prop("__v")]))),
                    s_return(e_ternary(e_call("is_array", vec![e_var("args")]), e_var("args"), e_array(vec![]))),
                ]),
        )
        .method(
            method("newInstance")
                .returns(t_class("object"))
                .body(vec![
                    s_assign("class", e_call("__elephc_refl_class", vec![e_this_prop("__name")])),
                    s_if(
                        e_binop(e_var("class"), BinOp::StrictEq, e_null()),
                        vec![
                            s_throw(e_new("Error", vec![e_binop(e_binop(e_str("Attribute class \""), BinOp::Concat, e_this_prop("__name")), BinOp::Concat, e_str("\" not found"))])),
                        ],
                        vec![],
                        None,
                    ),
                    s_assign("flags", e_call("__elephc_refl_attribute_flags", vec![e_var("class")])),
                    s_if(
                        e_binop(e_var("flags"), BinOp::Lt, e_int(0)),
                        vec![
                            s_throw(e_new("Error", vec![e_binop(e_binop(e_str("Attempting to use non-attribute class \""), BinOp::Concat, e_this_prop("__name")), BinOp::Concat, e_str("\" as attribute"))])),
                        ],
                        vec![],
                        None,
                    ),
                    s_if(
                        e_not(e_binop(e_var("flags"), BinOp::BitAnd, e_this_prop("__target"))),
                        vec![
                            s_throw(e_new("Error", vec![e_binop(e_binop(e_binop(e_binop(e_binop(e_binop(e_str("Attribute \""), BinOp::Concat, e_this_prop("__name")), BinOp::Concat, e_str("\" cannot target ")), BinOp::Concat, e_call("__elephc_refl_targets", vec![e_this_prop("__target")])), BinOp::Concat, e_str(" (allowed targets: ")), BinOp::Concat, e_call("__elephc_refl_targets", vec![e_var("flags")])), BinOp::Concat, e_str(")"))])),
                        ],
                        vec![],
                        None,
                    ),
                    s_if(
                        e_binop(e_this_prop("__repeated"), BinOp::And, e_not(e_binop(e_var("flags"), BinOp::BitAnd, e_int(128)))),
                        vec![
                            s_throw(e_new("Error", vec![e_binop(e_binop(e_str("Attribute \""), BinOp::Concat, e_this_prop("__name")), BinOp::Concat, e_str("\" must not be repeated"))])),
                        ],
                        vec![],
                        None,
                    ),
                    s_assign("args", e_ternary(e_binop(e_this_prop("__w"), BinOp::Lt, e_int(0)), e_method_call(e_this(), "getArguments", vec![]), e_call("__elephc_refl_array", vec![e_call("__elephc_refl_x_value", vec![e_this_prop("__w")])]))),
                    s_assign("name", e_index(e_var("class"), e_str("n"))),
                    s_assign("ctor", e_call("__elephc_refl_constructor", vec![e_var("class")])),
                    s_if(
                        e_binop(e_var("ctor"), BinOp::StrictEq, e_null()),
                        vec![
                            s_if(
                                e_binop(e_var("args"), BinOp::StrictNotEq, e_array(vec![])),
                                vec![
                                    s_throw(e_new("Error", vec![e_binop(e_binop(e_str("Attribute class "), BinOp::Concat, e_var("name")), BinOp::Concat, e_str(" does not have a constructor, cannot pass arguments"))])),
                                ],
                                vec![],
                                None,
                            ),
                            s_return(e_new_dynamic(e_var("name"), vec![])),
                        ],
                        vec![],
                        None,
                    ),
                    s_if(
                        e_not(e_binop(e_index(e_var("ctor"), e_str("flags")), BinOp::BitAnd, e_int(1))),
                        vec![
                            s_throw(e_new("Error", vec![e_binop(e_binop(e_str("Attribute constructor of class "), BinOp::Concat, e_var("name")), BinOp::Concat, e_str(" must be public"))])),
                        ],
                        vec![],
                        None,
                    ),
                    s_if(
                        e_not(e_call("isset", vec![e_index(e_var("class"), e_str("int"))])),
                        vec![
                            s_assign("args", e_call("__elephc_refl_bind", vec![e_var("ctor"), e_binop(e_index(e_index(e_call("__elephc_refl_methods", vec![e_var("class")]), e_str("__construct")), e_int(0)), BinOp::Concat, e_str("::__construct")), e_var("args"), e_this_prop("__site")])),
                        ],
                        vec![],
                        None,
                    ),
                    s_return(e_call("__elephc_refl_op_from", vec![e_this_prop("__site"), e_new_dynamic(e_var("name"), vec![e_spread(e_var("args"))])])),
                ]),
        )
        .method(
            method("__toString")
                .returns(TypeExpr::Str)
                .body(vec![
                    s_assign("args", e_null_coalesce(e_this_prop("__texts"), e_method_call(e_this(), "getArguments", vec![]))),
                    s_if(
                        e_binop(e_var("args"), BinOp::StrictEq, e_array(vec![])),
                        vec![
                            s_return(e_binop(e_binop(e_str("Attribute [ "), BinOp::Concat, e_this_prop("__name")), BinOp::Concat, e_str(" ]\n"))),
                        ],
                        vec![],
                        None,
                    ),
                    s_assign("out", e_binop(e_binop(e_binop(e_binop(e_str("Attribute [ "), BinOp::Concat, e_this_prop("__name")), BinOp::Concat, e_str(" ] {\n  - Arguments [")), BinOp::Concat, e_call("count", vec![e_var("args")])), BinOp::Concat, e_str("] {\n"))),
                    s_assign("i", e_int(0)),
                    s_foreach(e_var("args"), Some("key"), "value", vec![
                        s_assign("out", e_binop(e_var("out"), BinOp::Concat, e_binop(e_binop(e_binop(e_binop(e_str("    Argument #"), BinOp::Concat, e_var("i")), BinOp::Concat, e_str(" [ ")), BinOp::Concat, e_ternary(e_binop(e_this_prop("__texts"), BinOp::StrictEq, e_null()), e_binop(e_ternary(e_call("is_string", vec![e_var("key")]), e_binop(e_var("key"), BinOp::Concat, e_str(" = ")), e_str("")), BinOp::Concat, e_call("__elephc_refl_format", vec![e_var("value")])), e_ternary(e_call("is_array", vec![e_var("value")]), e_binop(e_index(e_var("value"), e_int(0)), BinOp::Concat, e_call("__elephc_refl_format", vec![e_index(e_var("value"), e_int(1))])), e_cast(CastType::String, e_var("value"))))), BinOp::Concat, e_str(" ]\n")))),
                        s_expr(e_post_inc("i")),
                    ]),
                    s_return(e_binop(e_var("out"), BinOp::Concat, e_str("  }\n}\n"))),
                ]),
        )
        .build()
}

/// `__elephc_refl_attribute_flags` — transcribed from the PHP form.
fn decl_fn_elephc_refl_attribute_flags() -> Stmt {
    function("__elephc_refl_attribute_flags")
        .param("class", t_mixed())
        .returns(TypeExpr::Int)
        .body(vec![
            s_if(
                e_call("isset", vec![e_index(e_var("class"), e_str("int"))]),
                vec![
                    s_assign("known", e_array_assoc(vec![(e_str("attribute"), e_int(1)), (e_str("returntypewillchange"), e_int(4)), (e_str("allowdynamicproperties"), e_int(1)), (e_str("sensitiveparameter"), e_int(32)), (e_str("override"), e_int(12)), (e_str("deprecated"), e_int(87)), (e_str("nodiscard"), e_int(6)), (e_str("delayedtargetvalidation"), e_int(127))])),
                    s_return(e_null_coalesce(e_index(e_var("known"), e_call("strtolower", vec![e_index(e_var("class"), e_str("n"))])), e_neg(e_int(1)))),
                ],
                vec![],
                None,
            ),
            s_foreach(e_null_coalesce(e_index(e_var("class"), e_str("attr")), e_array(vec![])), None, "item", vec![
                s_if(
                    e_binop(e_call("strtolower", vec![e_index(e_var("item"), e_int(0))]), BinOp::StrictNotEq, e_str("attribute")),
                    vec![
                        s_continue(1),
                    ],
                    vec![],
                    None,
                ),
                s_if(
                    e_not(e_call("isset", vec![e_index(e_var("item"), e_int(2))])),
                    vec![
                        s_return(e_int(127)),
                    ],
                    vec![],
                    None,
                ),
                s_assign("args", e_call("__elephc_refl_x_value", vec![e_index(e_var("item"), e_int(2))])),
                s_assign("flags", e_null_coalesce(e_index(e_var("args"), e_str("flags")), e_null_coalesce(e_index(e_var("args"), e_int(0)), e_int(127)))),
                s_if(
                    e_not(e_call("is_int", vec![e_var("flags")])),
                    vec![
                        s_throw(e_new("TypeError", vec![e_binop(e_binop(e_str("Attribute::__construct(): Argument #1 ($flags) must be of type int, "), BinOp::Concat, e_call("get_debug_type", vec![e_var("flags")])), BinOp::Concat, e_str(" given"))])),
                    ],
                    vec![],
                    None,
                ),
                s_if(
                    e_binop(e_var("flags"), BinOp::BitAnd, e_neg(e_int(256))),
                    vec![
                        s_throw(e_new("Error", vec![e_str("Invalid attribute flags specified")])),
                    ],
                    vec![],
                    None,
                ),
                s_return(e_var("flags")),
            ]),
            s_return(e_neg(e_int(1))),
        ])
        .build()
}

/// `__elephc_refl_constructor` — transcribed from the PHP form.
fn decl_fn_elephc_refl_constructor() -> Stmt {
    function("__elephc_refl_constructor")
        .param("class", t_mixed())
        .returns(t_mixed())
        .body(vec![
            s_assign("entry", e_null_coalesce(e_index(e_call("__elephc_refl_methods", vec![e_var("class")]), e_str("__construct")), e_null())),
            s_if(
                e_binop(e_var("entry"), BinOp::StrictEq, e_null()),
                vec![
                    s_return(e_null()),
                ],
                vec![],
                None,
            ),
            s_return(e_index(e_index(e_call("__elephc_refl_class", vec![e_index(e_var("entry"), e_int(0))]), e_str("m")), e_index(e_var("entry"), e_int(1)))),
        ])
        .build()
}

/// `__elephc_refl_parameter_text` — transcribed from the PHP form.
fn decl_fn_elephc_refl_parameter_text() -> Stmt {
    function("__elephc_refl_parameter_text")
        .param("owner", t_mixed())
        .param("p", t_mixed())
        .param("i", TypeExpr::Int)
        .returns(TypeExpr::Str)
        .body(vec![
            s_assign("optional", e_binop(e_var("i"), BinOp::GtEq, e_index(e_var("owner"), e_str("req")))),
            s_assign("out", e_binop(e_binop(e_binop(e_str("Parameter #"), BinOp::Concat, e_var("i")), BinOp::Concat, e_str(" [ ")), BinOp::Concat, e_ternary(e_var("optional"), e_str("<optional> "), e_str("<required> ")))),
            s_if(
                e_call("isset", vec![e_index(e_var("p"), e_str("t"))]),
                vec![
                    s_assign("out", e_binop(e_var("out"), BinOp::Concat, e_binop(e_call("__elephc_refl_dump_type", vec![e_index(e_var("p"), e_str("t"))]), BinOp::Concat, e_str(" ")))),
                ],
                vec![],
                None,
            ),
            s_if(
                e_call("isset", vec![e_index(e_var("p"), e_str("ref"))]),
                vec![
                    s_assign("out", e_binop(e_var("out"), BinOp::Concat, e_str("&"))),
                ],
                vec![],
                None,
            ),
            s_if(
                e_call("isset", vec![e_index(e_var("p"), e_str("var"))]),
                vec![
                    s_assign("out", e_binop(e_var("out"), BinOp::Concat, e_str("..."))),
                ],
                vec![],
                None,
            ),
            s_assign("out", e_binop(e_var("out"), BinOp::Concat, e_binop(e_str("$"), BinOp::Concat, e_index(e_var("p"), e_str("n"))))),
            s_if(
                e_binop(e_var("optional"), BinOp::And, e_not(e_call("isset", vec![e_index(e_var("p"), e_str("var"))]))),
                vec![
                    s_if(
                        e_call("isset", vec![e_index(e_var("owner"), e_str("int"))]),
                        vec![
                            s_assign("out", e_binop(e_var("out"), BinOp::Concat, e_binop(e_str(" = "), BinOp::Concat, e_null_coalesce(e_index(e_var("p"), e_str("it")), e_ternary(e_call("isset", vec![e_index(e_var("p"), e_str("dv"))]), e_call("__elephc_refl_internal_default", vec![e_var("p")]), e_str("<default>")))))),
                        ],
                        vec![
                        (e_call("isset", vec![e_index(e_var("p"), e_str("dv"))]), vec![
                            s_assign("out", e_binop(e_var("out"), BinOp::Concat, e_binop(e_str(" = "), BinOp::Concat, e_null_coalesce(e_index(e_var("p"), e_str("dt")), e_call("__elephc_refl_format", vec![e_call("__elephc_refl_x_value", vec![e_index(e_var("p"), e_str("dv"))])]))))),
                        ]),
                    ],
                        None,
                    ),
                ],
                vec![],
                None,
            ),
            s_return(e_binop(e_var("out"), BinOp::Concat, e_str(" ]"))),
        ])
        .build()
}

/// `__elephc_refl_internal_default` — transcribed from the PHP form.
fn decl_fn_elephc_refl_internal_default() -> Stmt {
    function("__elephc_refl_internal_default")
        .param("p", t_mixed())
        .returns(TypeExpr::Str)
        .body(vec![
            s_assign("v", e_call("__elephc_refl_x_value", vec![e_index(e_var("p"), e_str("dv"))])),
            s_if(
                e_binop(e_var("v"), BinOp::StrictEq, e_null()),
                vec![
                    s_return(e_str("null")),
                ],
                vec![],
                None,
            ),
            s_if(
                e_binop(e_var("v"), BinOp::StrictEq, e_str("")),
                vec![
                    s_return(e_str("\"\"")),
                ],
                vec![],
                None,
            ),
            s_return(e_null_coalesce(e_index(e_var("p"), e_str("dt")), e_ternary(e_call("is_string", vec![e_var("v")]), e_binop(e_binop(e_str("\""), BinOp::Concat, e_var("v")), BinOp::Concat, e_str("\"")), e_call("__elephc_refl_format", vec![e_var("v")])))),
        ])
        .build()
}

/// `__elephc_refl_function_text` — transcribed from the PHP form.
fn decl_fn_elephc_refl_function_text() -> Stmt {
    function("__elephc_refl_function_text")
        .param("f", t_mixed())
        .param("class", t_mixed())
        .param("scope", t_mixed())
        .param("indent", TypeExpr::Str)
        .param("closure", t_mixed())
        .returns(TypeExpr::Str)
        .body(vec![
            s_assign("internal", e_call("isset", vec![e_index(e_var("f"), e_str("int"))])),
            s_assign("flags", e_null_coalesce(e_index(e_var("f"), e_str("flags")), e_int(0))),
            s_assign("out", e_binop(e_call("__elephc_refl_indent_doc", vec![e_var("f"), e_var("indent")]), BinOp::Concat, e_var("indent"))),
            s_assign("out", e_binop(e_var("out"), BinOp::Concat, e_ternary(e_binop(e_var("closure"), BinOp::StrictNotEq, e_null()), e_str("Closure [ "), e_ternary(e_binop(e_var("class"), BinOp::StrictNotEq, e_null()), e_str("Method [ "), e_str("Function [ "))))),
            s_assign("out", e_binop(e_var("out"), BinOp::Concat, e_ternary(e_var("internal"), e_str("<internal"), e_str("<user")))),
            s_if(
                e_call("isset", vec![e_index(e_var("f"), e_str("depr"))]),
                vec![
                    s_assign("out", e_binop(e_var("out"), BinOp::Concat, e_str(", deprecated"))),
                ],
                vec![],
                None,
            ),
            s_if(
                e_binop(e_var("internal"), BinOp::And, e_call("isset", vec![e_index(e_var("f"), e_str("ext"))])),
                vec![
                    s_assign("out", e_binop(e_var("out"), BinOp::Concat, e_binop(e_str(":"), BinOp::Concat, e_index(e_var("f"), e_str("ext"))))),
                ],
                vec![],
                None,
            ),
            s_if(
                e_binop(e_binop(e_var("scope"), BinOp::StrictNotEq, e_null()), BinOp::And, e_binop(e_var("class"), BinOp::StrictNotEq, e_null())),
                vec![
                    s_if(
                        e_binop(e_index(e_var("class"), e_str("n")), BinOp::StrictNotEq, e_index(e_var("scope"), e_str("n"))),
                        vec![
                            s_assign("out", e_binop(e_var("out"), BinOp::Concat, e_binop(e_str(", inherits "), BinOp::Concat, e_index(e_var("class"), e_str("n"))))),
                        ],
                        vec![
                        (e_call("isset", vec![e_index(e_var("class"), e_str("parent"))]), vec![
                            s_assign("parent", e_call("__elephc_refl_class", vec![e_index(e_var("class"), e_str("parent"))])),
                            s_assign("entry", e_ternary(e_binop(e_var("parent"), BinOp::StrictEq, e_null()), e_null(), e_null_coalesce(e_index(e_call("__elephc_refl_methods", vec![e_var("parent")]), e_call("strtolower", vec![e_index(e_var("f"), e_str("n"))])), e_null()))),
                            s_if(
                                e_binop(e_var("entry"), BinOp::StrictNotEq, e_null()),
                                vec![
                                    s_assign("over", e_index(e_index(e_call("__elephc_refl_class", vec![e_index(e_var("entry"), e_int(0))]), e_str("m")), e_index(e_var("entry"), e_int(1)))),
                                    s_if(
                                        e_not(e_binop(e_index(e_var("over"), e_str("flags")), BinOp::BitAnd, e_int(4))),
                                        vec![
                                            s_assign("out", e_binop(e_var("out"), BinOp::Concat, e_binop(e_str(", overwrites "), BinOp::Concat, e_index(e_var("entry"), e_int(0))))),
                                        ],
                                        vec![],
                                        None,
                                    ),
                                ],
                                vec![],
                                None,
                            ),
                        ]),
                    ],
                        None,
                    ),
                ],
                vec![],
                None,
            ),
            s_if(
                e_binop(e_var("class"), BinOp::StrictNotEq, e_null()),
                vec![
                    s_assign("proto", e_ternary(e_call("isset", vec![e_index(e_var("f"), e_str("inv"))]), e_null(), e_call("__elephc_refl_prototype", vec![e_null_coalesce(e_var("scope"), e_var("class")), e_call("strtolower", vec![e_index(e_var("f"), e_str("n"))])]))),
                    s_if(
                        e_binop(e_var("proto"), BinOp::StrictNotEq, e_null()),
                        vec![
                            s_assign("out", e_binop(e_var("out"), BinOp::Concat, e_binop(e_str(", prototype "), BinOp::Concat, e_index(e_var("proto"), e_int(0))))),
                        ],
                        vec![],
                        None,
                    ),
                    s_if(
                        e_binop(e_call("strtolower", vec![e_index(e_var("f"), e_str("n"))]), BinOp::StrictEq, e_str("__construct")),
                        vec![
                            s_assign("out", e_binop(e_var("out"), BinOp::Concat, e_str(", ctor"))),
                        ],
                        vec![],
                        None,
                    ),
                ],
                vec![],
                None,
            ),
            s_assign("out", e_binop(e_var("out"), BinOp::Concat, e_str("> "))),
            s_if(
                e_binop(e_var("flags"), BinOp::BitAnd, e_int(64)),
                vec![
                    s_assign("out", e_binop(e_var("out"), BinOp::Concat, e_str("abstract "))),
                ],
                vec![],
                None,
            ),
            s_if(
                e_binop(e_var("flags"), BinOp::BitAnd, e_int(32)),
                vec![
                    s_assign("out", e_binop(e_var("out"), BinOp::Concat, e_str("final "))),
                ],
                vec![],
                None,
            ),
            s_if(
                e_binop(e_var("flags"), BinOp::BitAnd, e_int(16)),
                vec![
                    s_assign("out", e_binop(e_var("out"), BinOp::Concat, e_str("static "))),
                ],
                vec![],
                None,
            ),
            s_assign("out", e_binop(e_var("out"), BinOp::Concat, e_ternary(e_binop(e_binop(e_var("class"), BinOp::StrictNotEq, e_null()), BinOp::Or, e_call("isset", vec![e_index(e_var("f"), e_str("scope"))])), e_binop(e_call("__elephc_refl_visibility", vec![e_var("flags")]), BinOp::Concat, e_str(" method ")), e_str("function ")))),
            s_if(
                e_call("isset", vec![e_index(e_var("f"), e_str("byref"))]),
                vec![
                    s_assign("out", e_binop(e_var("out"), BinOp::Concat, e_str("&"))),
                ],
                vec![],
                None,
            ),
            s_assign("out", e_binop(e_var("out"), BinOp::Concat, e_binop(e_index(e_var("f"), e_str("n")), BinOp::Concat, e_str(" ] {\n")))),
            s_if(
                e_not(e_var("internal")),
                vec![
                    s_assign("out", e_binop(e_var("out"), BinOp::Concat, e_binop(e_binop(e_binop(e_binop(e_binop(e_binop(e_binop(e_var("indent"), BinOp::Concat, e_str("  @@ ")), BinOp::Concat, e_call("__elephc_refl_file", vec![e_var("f")])), BinOp::Concat, e_str(" ")), BinOp::Concat, e_index(e_var("f"), e_str("from"))), BinOp::Concat, e_str(" - ")), BinOp::Concat, e_index(e_var("f"), e_str("to"))), BinOp::Concat, e_str("\n")))),
                ],
                vec![],
                None,
            ),
            s_assign("inner", e_binop(e_var("indent"), BinOp::Concat, e_str("  "))),
            s_if(
                e_binop(e_binop(e_var("closure"), BinOp::StrictNotEq, e_null()), BinOp::And, e_binop(e_var("closure"), BinOp::StrictNotEq, e_array(vec![]))),
                vec![
                    s_assign("out", e_binop(e_var("out"), BinOp::Concat, e_binop(e_binop(e_binop(e_binop(e_str("\n"), BinOp::Concat, e_var("inner")), BinOp::Concat, e_str("- Bound Variables [")), BinOp::Concat, e_call("count", vec![e_var("closure")])), BinOp::Concat, e_str("] {\n")))),
                    s_assign("i", e_int(0)),
                    s_foreach(e_var("closure"), Some("name"), "value", vec![
                        s_assign("out", e_binop(e_var("out"), BinOp::Concat, e_binop(e_binop(e_binop(e_binop(e_binop(e_var("inner"), BinOp::Concat, e_str("    Variable #")), BinOp::Concat, e_var("i")), BinOp::Concat, e_str(" [ $")), BinOp::Concat, e_var("name")), BinOp::Concat, e_str(" ]\n")))),
                        s_expr(e_post_inc("i")),
                    ]),
                    s_assign("out", e_binop(e_var("out"), BinOp::Concat, e_binop(e_var("inner"), BinOp::Concat, e_str("}\n")))),
                ],
                vec![],
                None,
            ),
            s_assign("params", e_null_coalesce(e_index(e_var("f"), e_str("p")), e_array(vec![]))),
            s_if(
                e_binop(e_binop(e_binop(e_var("params"), BinOp::StrictNotEq, e_array(vec![])), BinOp::Or, e_binop(e_binop(e_var("internal"), BinOp::And, e_not(e_call("isset", vec![e_index(e_var("f"), e_str("inv"))]))), BinOp::And, e_not(e_call("isset", vec![e_index(e_var("f"), e_str("bare"))])))), BinOp::Or, e_call("isset", vec![e_index(e_var("f"), e_str("ret"))])),
                vec![
                    s_assign("out", e_binop(e_var("out"), BinOp::Concat, e_binop(e_binop(e_binop(e_binop(e_str("\n"), BinOp::Concat, e_var("inner")), BinOp::Concat, e_str("- Parameters [")), BinOp::Concat, e_call("count", vec![e_var("params")])), BinOp::Concat, e_str("] {\n")))),
                    s_foreach(e_var("params"), Some("i"), "p", vec![
                        s_assign("out", e_binop(e_var("out"), BinOp::Concat, e_binop(e_binop(e_binop(e_var("inner"), BinOp::Concat, e_str("  ")), BinOp::Concat, e_call("__elephc_refl_parameter_text", vec![e_var("f"), e_var("p"), e_var("i")])), BinOp::Concat, e_str("\n")))),
                    ]),
                    s_assign("out", e_binop(e_var("out"), BinOp::Concat, e_binop(e_var("inner"), BinOp::Concat, e_str("}\n")))),
                ],
                vec![],
                None,
            ),
            s_if(
                e_call("isset", vec![e_index(e_var("f"), e_str("ret"))]),
                vec![
                    s_assign("out", e_binop(e_var("out"), BinOp::Concat, e_binop(e_binop(e_binop(e_binop(e_str("  "), BinOp::Concat, e_var("indent")), BinOp::Concat, e_str("- Return [ ")), BinOp::Concat, e_call("__elephc_refl_dump_type", vec![e_index(e_var("f"), e_str("ret"))])), BinOp::Concat, e_str(" ]\n")))),
                ],
                vec![
                (e_call("isset", vec![e_index(e_var("f"), e_str("tent"))]), vec![
                    s_assign("out", e_binop(e_var("out"), BinOp::Concat, e_binop(e_binop(e_binop(e_binop(e_str("  "), BinOp::Concat, e_var("indent")), BinOp::Concat, e_str("- Tentative return [ ")), BinOp::Concat, e_call("__elephc_refl_dump_type", vec![e_index(e_var("f"), e_str("tent"))])), BinOp::Concat, e_str(" ]\n")))),
                ]),
            ],
                None,
            ),
            s_return(e_binop(e_binop(e_var("out"), BinOp::Concat, e_var("indent")), BinOp::Concat, e_str("}\n"))),
        ])
        .build()
}

/// `__elephc_refl_prototype` — transcribed from the PHP form.
fn decl_fn_elephc_refl_prototype() -> Stmt {
    function("__elephc_refl_prototype")
        .param("class", t_mixed())
        .param("key", TypeExpr::Str)
        .returns(t_mixed())
        .body(vec![
            s_if(
                e_binop(e_index(e_var("class"), e_str("kind")), BinOp::StrictEq, e_str("i")),
                vec![
                    s_return(e_null()),
                ],
                vec![],
                None,
            ),
            s_assign("own", e_null_coalesce(e_index(e_call("__elephc_refl_methods", vec![e_var("class")]), e_var("key")), e_null())),
            s_if(
                e_binop(e_binop(e_var("own"), BinOp::StrictEq, e_null()), BinOp::Or, e_binop(e_index(e_index(e_index(e_call("__elephc_refl_class", vec![e_index(e_var("own"), e_int(0))]), e_str("m")), e_index(e_var("own"), e_int(1))), e_str("flags")), BinOp::BitAnd, e_int(4))),
                vec![
                    s_return(e_null()),
                ],
                vec![],
                None,
            ),
            s_assign("found", e_null()),
            s_assign("known", e_array(vec![])),
            s_assign("parent", e_ternary(e_call("isset", vec![e_index(e_var("class"), e_str("parent"))]), e_call("__elephc_refl_class", vec![e_index(e_var("class"), e_str("parent"))]), e_null())),
            s_if(
                e_binop(e_var("parent"), BinOp::StrictNotEq, e_null()),
                vec![
                    s_assign("known", e_call("__elephc_refl_interfaces", vec![e_var("parent")])),
                    s_assign("over", e_null_coalesce(e_index(e_call("__elephc_refl_methods", vec![e_var("parent")]), e_var("key")), e_null())),
                    s_if(
                        e_binop(e_binop(e_var("over"), BinOp::StrictNotEq, e_null()), BinOp::And, e_not(e_binop(e_index(e_index(e_index(e_call("__elephc_refl_class", vec![e_index(e_var("over"), e_int(0))]), e_str("m")), e_index(e_var("over"), e_int(1))), e_str("flags")), BinOp::BitAnd, e_int(4)))),
                        vec![
                            s_assign("found", e_call("__elephc_refl_prototype", vec![e_var("parent"), e_var("key")])),
                            s_if(
                                e_binop(e_index(e_var("own"), e_int(0)), BinOp::StrictEq, e_index(e_var("class"), e_str("n"))),
                                vec![
                                    s_assign("found", e_null_coalesce(e_var("found"), e_var("over"))),
                                    s_if(
                                        e_binop(e_binop(e_var("key"), BinOp::StrictEq, e_str("__construct")), BinOp::And, e_not(e_binop(e_index(e_index(e_index(e_call("__elephc_refl_class", vec![e_index(e_var("found"), e_int(0))]), e_str("m")), e_index(e_var("found"), e_int(1))), e_str("flags")), BinOp::BitAnd, e_int(64)))),
                                        vec![
                                            s_assign("found", e_null()),
                                        ],
                                        vec![],
                                        None,
                                    ),
                                ],
                                vec![],
                                None,
                            ),
                        ],
                        vec![],
                        None,
                    ),
                ],
                vec![],
                None,
            ),
            s_assign("added", e_null_coalesce(e_index(e_var("class"), e_str("if")), e_array(vec![]))),
            s_if(
                e_binop(e_binop(e_binop(e_var("key"), BinOp::StrictEq, e_str("__tostring")), BinOp::And, e_binop(e_index(e_var("class"), e_str("kind")), BinOp::StrictNotEq, e_str("t"))), BinOp::And, e_binop(e_index(e_var("class"), e_str("n")), BinOp::StrictNotEq, e_str("Stringable"))),
                vec![
                    s_array_push("added", e_str("Stringable")),
                ],
                vec![],
                None,
            ),
            s_foreach(e_var("added"), None, "name", vec![
                s_assign("record", e_call("__elephc_refl_class", vec![e_var("name")])),
                s_if(
                    e_binop(e_binop(e_var("record"), BinOp::StrictEq, e_null()), BinOp::Or, e_call("in_array", vec![e_index(e_var("record"), e_str("n")), e_var("known"), e_bool(true)])),
                    vec![
                        s_continue(1),
                    ],
                    vec![],
                    None,
                ),
                s_assign("entry", e_null_coalesce(e_index(e_call("__elephc_refl_methods", vec![e_var("record")]), e_var("key")), e_null())),
                s_if(
                    e_binop(e_binop(e_var("entry"), BinOp::StrictNotEq, e_null()), BinOp::And, e_binop(e_index(e_var("entry"), e_int(0)), BinOp::StrictNotEq, e_index(e_var("own"), e_int(0)))),
                    vec![
                        s_assign("found", e_var("entry")),
                    ],
                    vec![],
                    None,
                ),
            ]),
            s_return(e_var("found")),
        ])
        .build()
}

/// `__elephc_refl_trace_arg` — transcribed from the PHP form.
fn decl_fn_elephc_refl_trace_arg() -> Stmt {
    function("__elephc_refl_trace_arg")
        .param("arg", t_mixed())
        .returns(TypeExpr::Str)
        .body(vec![
            s_if(
                e_binop(e_var("arg"), BinOp::StrictEq, e_null()),
                vec![
                    s_return(e_str("NULL")),
                ],
                vec![],
                None,
            ),
            s_if(
                e_call("is_bool", vec![e_var("arg")]),
                vec![
                    s_return(e_ternary(e_var("arg"), e_str("true"), e_str("false"))),
                ],
                vec![],
                None,
            ),
            s_if(
                e_call("is_array", vec![e_var("arg")]),
                vec![
                    s_return(e_str("Array")),
                ],
                vec![],
                None,
            ),
            s_if(
                e_call("is_float", vec![e_var("arg")]),
                vec![
                    s_if(
                        e_call("is_nan", vec![e_var("arg")]),
                        vec![
                            s_return(e_str("NAN")),
                        ],
                        vec![],
                        None,
                    ),
                    s_if(
                        e_call("is_infinite", vec![e_var("arg")]),
                        vec![
                            s_return(e_ternary(e_binop(e_var("arg"), BinOp::Gt, e_int(0)), e_str("INF"), e_str("-INF"))),
                        ],
                        vec![],
                        None,
                    ),
                    s_assign("text", e_call("strtoupper", vec![e_cast(CastType::String, e_call("json_encode", vec![e_var("arg")]))])),
                    s_return(e_ternary(e_binop(e_binop(e_call("strpos", vec![e_var("text"), e_str(".")]), BinOp::StrictEq, e_bool(false)), BinOp::And, e_binop(e_call("strpos", vec![e_var("text"), e_str("E")]), BinOp::StrictEq, e_bool(false))), e_binop(e_var("text"), BinOp::Concat, e_str(".0")), e_var("text"))),
                ],
                vec![],
                None,
            ),
            s_if(
                e_instance_of(e_var("arg"), "UnitEnum"),
                vec![
                    s_return(e_binop(e_binop(e_call("get_class", vec![e_var("arg")]), BinOp::Concat, e_str("::")), BinOp::Concat, e_prop(e_var("arg"), "name"))),
                ],
                vec![],
                None,
            ),
            s_if(
                e_call("is_object", vec![e_var("arg")]),
                vec![
                    s_return(e_binop(e_binop(e_str("Object("), BinOp::Concat, e_call("get_class", vec![e_var("arg")])), BinOp::Concat, e_str(")"))),
                ],
                vec![],
                None,
            ),
            s_if(
                e_not(e_call("is_string", vec![e_var("arg")])),
                vec![
                    s_return(e_cast(CastType::String, e_var("arg"))),
                ],
                vec![],
                None,
            ),
            s_assign("text", e_str("'")),
            s_foreach(e_call("str_split", vec![e_call("substr", vec![e_var("arg"), e_int(0), e_int(15)])]), None, "char", vec![
                s_assign("code", e_call("ord", vec![e_var("char")])),
                s_assign("at", e_ternary(e_binop(e_var("char"), BinOp::StrictEq, e_str("")), e_bool(false), e_call("strpos", vec![e_str("\n\r\t\u{c}\u{b}\\\u{1b}"), e_var("char")]))),
                s_if(
                    e_binop(e_var("at"), BinOp::StrictNotEq, e_bool(false)),
                    vec![
                        s_assign("text", e_binop(e_var("text"), BinOp::Concat, e_binop(e_str("\\"), BinOp::Concat, e_call("substr", vec![e_str("nrtfv\\e"), e_var("at"), e_int(1)])))),
                    ],
                    vec![
                    (e_binop(e_binop(e_var("char"), BinOp::StrictNotEq, e_str("")), BinOp::And, e_binop(e_binop(e_var("code"), BinOp::Lt, e_int(32)), BinOp::Or, e_binop(e_var("code"), BinOp::Gt, e_int(126)))), vec![
                        s_assign("text", e_binop(e_var("text"), BinOp::Concat, e_binop(e_binop(e_str("\\x"), BinOp::Concat, e_ternary(e_binop(e_var("code"), BinOp::Lt, e_int(16)), e_str("0"), e_str(""))), BinOp::Concat, e_call("strtoupper", vec![e_call("dechex", vec![e_var("code")])])))),
                    ]),
                ],
                    Some(vec![
                    s_assign("text", e_binop(e_var("text"), BinOp::Concat, e_var("char"))),
                ]),
                ),
            ]),
            s_return(e_binop(e_var("text"), BinOp::Concat, e_ternary(e_binop(e_call("strlen", vec![e_var("arg")]), BinOp::Gt, e_int(15)), e_str("...'"), e_str("'")))),
        ])
        .build()
}

/// `__elephc_refl_relative` — transcribed from the PHP form.
fn decl_fn_elephc_refl_relative() -> Stmt {
    function("__elephc_refl_relative")
        .param("name", TypeExpr::Str)
        .param("class", TypeExpr::Str)
        .returns(TypeExpr::Str)
        .body(vec![
            s_if(
                e_binop(e_binop(e_var("class"), BinOp::StrictNotEq, e_str("")), BinOp::And, e_binop(e_call("strcasecmp", vec![e_var("name"), e_str("self")]), BinOp::StrictEq, e_int(0))),
                vec![
                    s_return(e_var("class")),
                ],
                vec![],
                None,
            ),
            s_if(
                e_binop(e_binop(e_var("class"), BinOp::StrictNotEq, e_str("")), BinOp::And, e_binop(e_call("strcasecmp", vec![e_var("name"), e_str("parent")]), BinOp::StrictEq, e_int(0))),
                vec![
                    s_return(e_null_coalesce(e_index(e_call("__elephc_refl_class", vec![e_var("class")]), e_str("parent")), e_var("name"))),
                ],
                vec![],
                None,
            ),
            s_return(e_var("name")),
        ])
        .build()
}

/// `__elephc_refl_has_type` — transcribed from the PHP form.
fn decl_fn_elephc_refl_has_type() -> Stmt {
    function("__elephc_refl_has_type")
        .param("value", t_mixed())
        .param("member", TypeExpr::Str)
        .param("class", TypeExpr::Str)
        .returns(TypeExpr::Bool)
        .body(vec![
            s_switch(e_call("strtolower", vec![e_var("member")]), vec![
                (vec![e_str("mixed")], vec![
                    s_return(e_bool(true)),
                ]),
                (vec![e_str("int")], vec![
                    s_return(e_call("is_int", vec![e_var("value")])),
                ]),
                (vec![e_str("string")], vec![
                    s_return(e_call("is_string", vec![e_var("value")])),
                ]),
                (vec![e_str("array")], vec![
                    s_return(e_call("is_array", vec![e_var("value")])),
                ]),
                (vec![e_str("bool")], vec![
                    s_return(e_call("is_bool", vec![e_var("value")])),
                ]),
                (vec![e_str("float")], vec![
                    s_return(e_call("is_float", vec![e_var("value")])),
                ]),
                (vec![e_str("null")], vec![
                    s_return(e_binop(e_var("value"), BinOp::StrictEq, e_null())),
                ]),
                (vec![e_str("object")], vec![
                    s_return(e_call("is_object", vec![e_var("value")])),
                ]),
                (vec![e_str("callable")], vec![
                    s_return(e_call("is_callable", vec![e_var("value")])),
                ]),
                (vec![e_str("iterable")], vec![
                    s_return(e_call("is_iterable", vec![e_var("value")])),
                ]),
                (vec![e_str("false")], vec![
                    s_return(e_binop(e_var("value"), BinOp::StrictEq, e_bool(false))),
                ]),
                (vec![e_str("true")], vec![
                    s_return(e_binop(e_var("value"), BinOp::StrictEq, e_bool(true))),
                ]),
            ], None),
            s_if(
                e_not(e_call("is_object", vec![e_var("value")])),
                vec![
                    s_return(e_bool(false)),
                ],
                vec![],
                None,
            ),
            s_foreach(e_call("explode", vec![e_str("&"), e_var("member")]), None, "name", vec![
                s_if(
                    e_not(e_call("is_a", vec![e_var("value"), e_call("__elephc_refl_relative", vec![e_var("name"), e_var("class")])])),
                    vec![
                        s_return(e_bool(false)),
                    ],
                    vec![],
                    None,
                ),
            ]),
            s_return(e_bool(true)),
        ])
        .build()
}

/// `__elephc_refl_weak` — transcribed from the PHP form.
fn decl_fn_elephc_refl_weak() -> Stmt {
    function("__elephc_refl_weak")
        .param("value", t_mixed())
        .param("members", t_array())
        .returns(t_nullable(t_array()))
        .body(vec![
            s_assign("text", e_binop(e_call("is_string", vec![e_var("value")]), BinOp::Or, e_instance_of(e_var("value"), "Stringable"))),
            s_if(
                e_binop(e_not(e_var("text")), BinOp::And, e_not(e_call("is_scalar", vec![e_var("value")]))),
                vec![
                    s_return(e_null()),
                ],
                vec![],
                None,
            ),
            s_assign("float", e_call("in_array", vec![e_str("float"), e_var("members"), e_bool(true)])),
            s_if(
                e_not(e_call("is_object", vec![e_var("value")])),
                vec![
                    s_if(
                        e_call("in_array", vec![e_str("int"), e_var("members"), e_bool(true)]),
                        vec![
                            s_assign("number", e_var("value")),
                            s_if(
                                e_call("is_string", vec![e_var("value")]),
                                vec![
                                    s_assign("number", e_ternary(e_call("is_numeric", vec![e_var("value")]), e_binop(e_var("value"), BinOp::Add, e_int(0)), e_null())),
                                ],
                                vec![],
                                None,
                            ),
                            s_if(
                                e_binop(e_call("is_float", vec![e_var("number")]), BinOp::And, e_var("float")),
                                vec![
                                    s_return(e_array(vec![e_var("number")])),
                                ],
                                vec![],
                                None,
                            ),
                            s_if(
                                e_binop(e_call("is_float", vec![e_var("number")]), BinOp::And, e_not(e_binop(e_binop(e_var("number"), BinOp::GtEq, e_neg(e_float(9.223372036854776e18))), BinOp::And, e_binop(e_var("number"), BinOp::Lt, e_float(9.223372036854776e18))))),
                                vec![
                                    s_assign("number", e_null()),
                                ],
                                vec![],
                                None,
                            ),
                            s_if(
                                e_binop(e_var("number"), BinOp::StrictNotEq, e_null()),
                                vec![
                                    s_if(
                                        e_binop(e_binop(e_binop(e_const("PHP_VERSION_ID"), BinOp::GtEq, e_int(80100)), BinOp::And, e_call("is_float", vec![e_var("number")])), BinOp::And, e_binop(e_call("floor", vec![e_var("number")]), BinOp::StrictNotEq, e_var("number"))),
                                        vec![
                                            s_expr(e_call("__elephc_builtin_deprecated", vec![e_binop(e_binop(e_str("Implicit conversion from float"), BinOp::Concat, e_ternary(e_call("is_string", vec![e_var("value")]), e_binop(e_binop(e_str("-string \""), BinOp::Concat, e_var("value")), BinOp::Concat, e_str("\"")), e_binop(e_str(" "), BinOp::Concat, e_call("__elephc_refl_float", vec![e_var("number"), e_bool(false)])))), BinOp::Concat, e_str(" to int loses precision"))])),
                                        ],
                                        vec![],
                                        None,
                                    ),
                                    s_return(e_array(vec![e_cast(CastType::Int, e_var("number"))])),
                                ],
                                vec![],
                                None,
                            ),
                        ],
                        vec![],
                        None,
                    ),
                    s_if(
                        e_binop(e_var("float"), BinOp::And, e_binop(e_not(e_call("is_string", vec![e_var("value")])), BinOp::Or, e_call("is_numeric", vec![e_var("value")]))),
                        vec![
                            s_return(e_array(vec![e_cast(CastType::Float, e_var("value"))])),
                        ],
                        vec![],
                        None,
                    ),
                ],
                vec![],
                None,
            ),
            s_if(
                e_call("in_array", vec![e_str("string"), e_var("members"), e_bool(true)]),
                vec![
                    s_return(e_array(vec![e_cast(CastType::String, e_var("value"))])),
                ],
                vec![],
                None,
            ),
            s_return(e_ternary(e_binop(e_not(e_call("is_object", vec![e_var("value")])), BinOp::And, e_call("in_array", vec![e_str("bool"), e_var("members"), e_bool(true)])), e_array(vec![e_cast(CastType::Bool, e_var("value"))]), e_null())),
        ])
        .build()
}

/// `__elephc_refl_ignore_args` — transcribed from the PHP form.
fn decl_fn_elephc_refl_ignore_args() -> Stmt {
    function("__elephc_refl_ignore_args")
        .returns(TypeExpr::Bool)
        .body(vec![
            s_return(e_bool(false)),
        ])
        .build()
}

/// `__elephc_refl_refuse_call` — transcribed from the PHP form.
fn decl_fn_elephc_refl_refuse_call() -> Stmt {
    function("__elephc_refl_refuse_call")
        .param("error", t_class("Throwable"))
        .param("f", t_mixed())
        .param("label", TypeExpr::Str)
        .param("args", t_array())
        .param("site", TypeExpr::Int)
        .returns(TypeExpr::Void)
        .body(vec![
            s_assign("line", e_binop(e_var("site"), BinOp::BitAnd, e_int(4294967295))),
            s_assign("file", e_index(e_call("__elephc_refl_record", vec![e_str("files:")]), e_binop(e_var("site"), BinOp::ShiftRight, e_int(32)))),
            s_assign("at", e_call("strpos", vec![e_var("label"), e_str("::")])),
            s_assign("function", e_ternary(e_binop(e_var("at"), BinOp::StrictEq, e_bool(false)), e_var("label"), e_call("substr", vec![e_var("label"), e_binop(e_var("at"), BinOp::Add, e_int(2))]))),
            s_assign("class", e_ternary(e_binop(e_var("at"), BinOp::StrictEq, e_bool(false)), e_str(""), e_call("substr", vec![e_var("label"), e_int(0), e_var("at")]))),
            s_assign("type", e_ternary(e_binop(e_var("at"), BinOp::StrictEq, e_bool(false)), e_str(""), e_ternary(e_binop(e_index(e_var("f"), e_str("flags")), BinOp::BitAnd, e_int(16)), e_str("::"), e_str("->")))),
            s_assign("frame", e_array_assoc(vec![(e_str("function"), e_var("function"))])),
            s_if(
                e_binop(e_binop(e_var("at"), BinOp::StrictNotEq, e_bool(false)), BinOp::And, e_binop(e_var("line"), BinOp::Gt, e_int(0))),
                vec![
                    s_assign("frame", e_array_assoc(vec![(e_str("file"), e_var("file")), (e_str("line"), e_var("line")), (e_str("function"), e_var("function"))])),
                ],
                vec![],
                None,
            ),
            s_if(
                e_binop(e_var("at"), BinOp::StrictNotEq, e_bool(false)),
                vec![
                    s_array_assign("frame", e_str("class"), e_var("class")),
                    s_array_assign("frame", e_str("type"), e_var("type")),
                ],
                vec![],
                None,
            ),
            s_assign("text", e_binop(e_binop(e_binop(e_binop(e_str("#0 "), BinOp::Concat, e_ternary(e_binop(e_var("line"), BinOp::Gt, e_int(0)), e_binop(e_binop(e_binop(e_var("file"), BinOp::Concat, e_str("(")), BinOp::Concat, e_var("line")), BinOp::Concat, e_str(")")), e_str("[internal function]"))), BinOp::Concat, e_str(": ")), BinOp::Concat, e_call("str_replace", vec![e_str("::"), e_var("type"), e_var("label")])), BinOp::Concat, e_str("("))),
            s_if(
                e_not(e_call("__elephc_refl_ignore_args", vec![])),
                vec![
                    s_assign("params", e_null_coalesce(e_index(e_var("f"), e_str("p")), e_array(vec![]))),
                    s_assign("last", e_binop(e_call("count", vec![e_var("params")]), BinOp::Sub, e_int(1))),
                    s_assign("kept", e_array(vec![])),
                    s_assign("next", e_str("")),
                    s_foreach(e_var("args"), Some("key"), "arg", vec![
                        s_assign("p", e_null_coalesce(e_index(e_var("params"), e_var("key")), e_ternary(e_binop(e_binop(e_var("last"), BinOp::GtEq, e_int(0)), BinOp::And, e_call("isset", vec![e_index(e_index(e_var("params"), e_var("last")), e_str("var"))])), e_index(e_var("params"), e_var("last")), e_null()))),
                        s_foreach(e_null_coalesce(e_index(e_var("p"), e_str("attr")), e_array(vec![])), None, "attribute", vec![
                            s_if(
                                e_binop(e_call("strcasecmp", vec![e_index(e_var("attribute"), e_int(0)), e_str("SensitiveParameter")]), BinOp::StrictEq, e_int(0)),
                                vec![
                                    s_assign("arg", e_new("SensitiveParameterValue", vec![e_var("arg")])),
                                    s_break(1),
                                ],
                                vec![],
                                None,
                            ),
                        ]),
                        s_array_assign("kept", e_var("key"), e_var("arg")),
                        s_assign("text", e_binop(e_var("text"), BinOp::Concat, e_binop(e_binop(e_var("next"), BinOp::Concat, e_ternary(e_call("is_string", vec![e_var("key")]), e_binop(e_var("key"), BinOp::Concat, e_str(": ")), e_str(""))), BinOp::Concat, e_call("__elephc_refl_trace_arg", vec![e_var("arg")])))),
                        s_assign("next", e_str(", ")),
                    ]),
                    s_array_assign("frame", e_str("args"), e_var("kept")),
                ],
                vec![],
                None,
            ),
            s_assign("text", e_binop(e_var("text"), BinOp::Concat, e_str(")"))),
            s_foreach(e_call("explode", vec![e_str("\n"), e_method_call(e_var("error"), "getTraceAsString", vec![])]), Some("i"), "entry", vec![
                s_assign("text", e_binop(e_var("text"), BinOp::Concat, e_binop(e_binop(e_str("\n#"), BinOp::Concat, e_binop(e_var("i"), BinOp::Add, e_int(1))), BinOp::Concat, e_call("substr", vec![e_var("entry"), e_cast(CastType::Int, e_call("strpos", vec![e_var("entry"), e_str(" ")]))])))),
            ]),
            s_expr(e_call("__elephc_refl_op_place", vec![e_var("error"), e_null_coalesce(e_index(e_var("f"), e_str("from")), e_method_call(e_var("error"), "getLine", vec![])), e_var("text"), e_var("frame")])),
            s_throw(e_var("error")),
        ])
        .build()
}

/// `__elephc_refl_bind` — transcribed from the PHP form.
fn decl_fn_elephc_refl_bind() -> Stmt {
    function("__elephc_refl_bind")
        .param("f", t_mixed())
        .param("label", TypeExpr::Str)
        .param("args", t_array())
        .param("site", TypeExpr::Int)
        .returns(t_array())
        .body(vec![
            s_if(
                e_not(e_call("array_is_list", vec![e_var("args")])),
                vec![
                    s_assign("named", e_bool(false)),
                    s_foreach(e_var("args"), Some("key"), "value", vec![
                        s_if(
                            e_call("is_string", vec![e_var("key")]),
                            vec![
                                s_assign("named", e_bool(true)),
                            ],
                            vec![
                            (e_var("named"), vec![
                                s_throw(e_new("Error", vec![e_str("Cannot use positional argument after named argument")])),
                            ]),
                        ],
                            None,
                        ),
                    ]),
                    s_assign("args", e_call("array_merge", vec![e_array(vec![]), e_var("args")])),
                ],
                vec![],
                None,
            ),
            s_assign("required", e_index(e_var("f"), e_str("req"))),
            s_assign("given", e_call("count", vec![e_var("args")])),
            s_assign("list", e_call("array_is_list", vec![e_var("args")])),
            s_assign("params", e_null_coalesce(e_index(e_var("f"), e_str("p")), e_array(vec![]))),
            s_foreach(e_ternary(e_var("list"), e_var("params"), e_array(vec![])), Some("i"), "p", vec![
                s_if(
                    e_binop(e_not(e_call("isset", vec![e_index(e_var("p"), e_str("ref"))])), BinOp::Or, e_call("isset", vec![e_index(e_var("p"), e_str("prefer"))])),
                    vec![
                        s_continue(1),
                    ],
                    vec![],
                    None,
                ),
                s_for(Some(s_assign("at", e_var("i"))), Some(e_binop(e_var("at"), BinOp::Lt, e_var("given"))), Some(s_expr(e_post_inc("at"))), vec![
                    s_if(
                        e_binop(e_call("__elephc_refl_op_reference", vec![e_var("args"), e_var("at")]), BinOp::StrictEq, e_int(0)),
                        vec![
                            s_expr(e_call("__elephc_builtin_warning", vec![e_binop(e_binop(e_binop(e_binop(e_var("label"), BinOp::Concat, e_str("(): Argument #")), BinOp::Concat, e_binop(e_var("at"), BinOp::Add, e_int(1))), BinOp::Concat, e_ternary(e_call("isset", vec![e_index(e_var("p"), e_str("var"))]), e_str(""), e_binop(e_binop(e_str(" ($"), BinOp::Concat, e_index(e_var("p"), e_str("n"))), BinOp::Concat, e_str(")")))), BinOp::Concat, e_str(" must be passed by reference, value given"))])),
                        ],
                        vec![],
                        None,
                    ),
                    s_if(
                        e_not(e_call("isset", vec![e_index(e_var("p"), e_str("var"))])),
                        vec![
                            s_break(1),
                        ],
                        vec![],
                        None,
                    ),
                ]),
            ]),
            s_assign("where", e_str("")),
            s_if(
                e_binop(e_var("site"), BinOp::Gt, e_int(0)),
                vec![
                    s_assign("where", e_binop(e_binop(e_binop(e_str(" in "), BinOp::Concat, e_index(e_call("__elephc_refl_record", vec![e_str("files:")]), e_binop(e_var("site"), BinOp::ShiftRight, e_int(32)))), BinOp::Concat, e_str(" on line ")), BinOp::Concat, e_binop(e_var("site"), BinOp::BitAnd, e_int(4294967295)))),
                ],
                vec![],
                None,
            ),
            s_if(
                e_binop(e_var("list"), BinOp::And, e_binop(e_var("given"), BinOp::Lt, e_var("required"))),
                vec![
                    s_assign("exact", e_binop(e_binop(e_call("count", vec![e_var("params")]), BinOp::Sub, e_ternary(e_call("isset", vec![e_index(e_call("end", vec![e_var("params")]), e_str("var"))]), e_int(1), e_int(0))), BinOp::StrictEq, e_var("required"))),
                    s_if(
                        e_call("isset", vec![e_index(e_var("f"), e_str("int"))]),
                        vec![
                            s_throw(e_new("ArgumentCountError", vec![e_binop(e_binop(e_binop(e_binop(e_binop(e_binop(e_binop(e_binop(e_var("label"), BinOp::Concat, e_str("() expects ")), BinOp::Concat, e_ternary(e_var("exact"), e_str("exactly "), e_str("at least "))), BinOp::Concat, e_var("required")), BinOp::Concat, e_str(" argument")), BinOp::Concat, e_ternary(e_binop(e_var("required"), BinOp::StrictEq, e_int(1)), e_str(""), e_str("s"))), BinOp::Concat, e_str(", ")), BinOp::Concat, e_var("given")), BinOp::Concat, e_str(" given"))])),
                        ],
                        vec![],
                        None,
                    ),
                    s_assign("error", e_new("ArgumentCountError", vec![e_binop(e_binop(e_binop(e_binop(e_binop(e_binop(e_binop(e_binop(e_binop(e_str("Too few arguments to function "), BinOp::Concat, e_var("label")), BinOp::Concat, e_str("(), ")), BinOp::Concat, e_var("given")), BinOp::Concat, e_str(" passed")), BinOp::Concat, e_var("where")), BinOp::Concat, e_str(" and ")), BinOp::Concat, e_ternary(e_var("exact"), e_str("exactly "), e_str("at least "))), BinOp::Concat, e_var("required")), BinOp::Concat, e_str(" expected"))])),
                    s_expr(e_call("__elephc_refl_refuse_call", vec![e_var("error"), e_var("f"), e_var("label"), e_var("args"), e_var("site")])),
                ],
                vec![],
                None,
            ),
            s_if(
                e_call("isset", vec![e_index(e_var("f"), e_str("int"))]),
                vec![
                    s_return(e_var("args")),
                ],
                vec![],
                None,
            ),
            s_assign("last", e_binop(e_call("count", vec![e_var("params")]), BinOp::Sub, e_int(1))),
            s_assign("variadic", e_binop(e_binop(e_var("last"), BinOp::GtEq, e_int(0)), BinOp::And, e_call("isset", vec![e_index(e_index(e_var("params"), e_var("last")), e_str("var"))]))),
            s_assign("fixed", e_ternary(e_var("variadic"), e_var("last"), e_binop(e_var("last"), BinOp::Add, e_int(1)))),
            s_assign("order", e_call("array_keys", vec![e_var("args")])),
            s_assign("position", e_int(0)),
            s_assign("highest", e_neg(e_int(1))),
            s_if(
                e_not(e_var("list")),
                vec![
                    s_assign("keys", e_array(vec![])),
                    s_assign("rest", e_array(vec![])),
                    s_assign("missing", e_neg(e_int(1))),
                    s_foreach(e_var("order"), Some("index"), "key", vec![
                        s_assign("at", e_var("key")),
                        s_if(
                            e_call("is_string", vec![e_var("key")]),
                            vec![
                                s_assign("at", e_neg(e_int(1))),
                                s_foreach(e_var("params"), Some("i"), "p", vec![
                                    s_if(
                                        e_binop(e_binop(e_var("i"), BinOp::Lt, e_var("fixed")), BinOp::And, e_binop(e_index(e_var("p"), e_str("n")), BinOp::StrictEq, e_var("key"))),
                                        vec![
                                            s_assign("at", e_var("i")),
                                        ],
                                        vec![],
                                        None,
                                    ),
                                ]),
                                s_if(
                                    e_ternary(e_binop(e_var("at"), BinOp::Lt, e_int(0)), e_not(e_var("variadic")), e_call("isset", vec![e_index(e_var("keys"), e_var("at"))])),
                                    vec![
                                        s_return(e_var("args")),
                                    ],
                                    vec![],
                                    None,
                                ),
                            ],
                            vec![],
                            Some(vec![
                            s_expr(e_post_inc("position")),
                        ]),
                        ),
                        s_assign("p", e_null_coalesce(e_index(e_var("params"), e_ternary(e_binop(e_var("at"), BinOp::Lt, e_int(0)), e_var("last"), e_var("at"))), e_index(e_var("params"), e_var("last")))),
                        s_if(
                            e_binop(e_binop(e_call("isset", vec![e_index(e_var("p"), e_str("ref"))]), BinOp::And, e_not(e_call("isset", vec![e_index(e_var("p"), e_str("prefer"))]))), BinOp::And, e_binop(e_call("__elephc_refl_op_reference", vec![e_var("args"), e_var("index")]), BinOp::StrictEq, e_int(0))),
                            vec![
                                s_expr(e_call("__elephc_builtin_warning", vec![e_binop(e_binop(e_binop(e_binop(e_var("label"), BinOp::Concat, e_str("(): Argument #")), BinOp::Concat, e_binop(e_ternary(e_binop(e_var("at"), BinOp::Lt, e_int(0)), e_var("fixed"), e_cast(CastType::Int, e_var("at"))), BinOp::Add, e_int(1))), BinOp::Concat, e_ternary(e_call("isset", vec![e_index(e_var("p"), e_str("var"))]), e_str(""), e_binop(e_binop(e_str(" ($"), BinOp::Concat, e_index(e_var("p"), e_str("n"))), BinOp::Concat, e_str(")")))), BinOp::Concat, e_str(" must be passed by reference, value given"))])),
                            ],
                            vec![],
                            None,
                        ),
                        s_if(
                            e_binop(e_binop(e_var("at"), BinOp::Lt, e_int(0)), BinOp::Or, e_binop(e_var("at"), BinOp::GtEq, e_var("fixed"))),
                            vec![
                                s_array_push("rest", e_var("key")),
                            ],
                            vec![],
                            Some(vec![
                            s_array_assign("keys", e_var("at"), e_var("key")),
                        ]),
                        ),
                    ]),
                    s_assign("order", e_array(vec![])),
                    s_for(Some(s_assign("at", e_int(0))), Some(e_binop(e_var("at"), BinOp::Lt, e_var("fixed"))), Some(s_expr(e_post_inc("at"))), vec![
                        s_if(
                            e_call("isset", vec![e_index(e_var("keys"), e_var("at"))]),
                            vec![
                                s_array_push("order", e_index(e_var("keys"), e_var("at"))),
                            ],
                            vec![
                            (e_binop(e_var("at"), BinOp::Lt, e_var("required")), vec![
                                s_assign("missing", e_ternary(e_binop(e_var("missing"), BinOp::Lt, e_int(0)), e_var("at"), e_var("missing"))),
                            ]),
                        ],
                            None,
                        ),
                    ]),
                    s_foreach(e_var("keys"), Some("at"), "key", vec![
                        s_if(
                            e_binop(e_var("at"), BinOp::Gt, e_var("highest")),
                            vec![
                                s_assign("highest", e_var("at")),
                            ],
                            vec![],
                            None,
                        ),
                    ]),
                    s_if(
                        e_binop(e_var("missing"), BinOp::GtEq, e_int(0)),
                        vec![
                            s_assign("bound", e_array(vec![])),
                            s_for(Some(s_assign("at", e_int(0))), Some(e_binop(e_var("at"), BinOp::LtEq, e_var("highest"))), Some(s_expr(e_post_inc("at"))), vec![
                                s_array_push("bound", e_ternary(e_call("isset", vec![e_index(e_var("keys"), e_var("at"))]), e_index(e_var("args"), e_index(e_var("keys"), e_var("at"))), e_null())),
                            ]),
                            s_foreach(e_var("rest"), None, "key", vec![
                                s_array_assign("bound", e_var("key"), e_index(e_var("args"), e_var("key"))),
                            ]),
                            s_assign("text", e_binop(e_binop(e_binop(e_binop(e_binop(e_var("label"), BinOp::Concat, e_str("(): Argument #")), BinOp::Concat, e_binop(e_var("missing"), BinOp::Add, e_int(1))), BinOp::Concat, e_str(" ($")), BinOp::Concat, e_index(e_index(e_var("params"), e_var("missing")), e_str("n"))), BinOp::Concat, e_str(") not passed"))),
                            s_if(
                                e_binop(e_var("highest"), BinOp::Lt, e_int(0)),
                                vec![
                                    s_assign("text", e_binop(e_binop(e_binop(e_binop(e_binop(e_binop(e_binop(e_str("Too few arguments to function "), BinOp::Concat, e_var("label")), BinOp::Concat, e_str("(), 0 passed")), BinOp::Concat, e_var("where")), BinOp::Concat, e_str(" and ")), BinOp::Concat, e_ternary(e_binop(e_var("fixed"), BinOp::StrictEq, e_var("required")), e_str("exactly "), e_str("at least "))), BinOp::Concat, e_var("required")), BinOp::Concat, e_str(" expected"))),
                                ],
                                vec![],
                                None,
                            ),
                            s_expr(e_call("__elephc_refl_refuse_call", vec![e_new("ArgumentCountError", vec![e_var("text")]), e_var("f"), e_var("label"), e_var("bound"), e_var("site")])),
                        ],
                        vec![],
                        None,
                    ),
                    s_foreach(e_var("rest"), None, "key", vec![
                        s_array_push("order", e_var("key")),
                    ]),
                ],
                vec![],
                None,
            ),
            s_assign("names", e_ternary(e_binop(e_var("position"), BinOp::Gt, e_var("fixed")), e_var("position"), e_var("fixed"))),
            s_foreach(e_var("order"), None, "key", vec![
                s_assign("value", e_index(e_var("args"), e_var("key"))),
                s_assign("at", e_var("key")),
                s_if(
                    e_call("is_string", vec![e_var("key")]),
                    vec![
                        s_assign("at", e_var("names")),
                        s_foreach(e_var("params"), Some("i"), "p", vec![
                            s_if(
                                e_binop(e_binop(e_var("i"), BinOp::Lt, e_var("fixed")), BinOp::And, e_binop(e_index(e_var("p"), e_str("n")), BinOp::StrictEq, e_var("key"))),
                                vec![
                                    s_assign("at", e_var("i")),
                                ],
                                vec![],
                                None,
                            ),
                        ]),
                    ],
                    vec![],
                    None,
                ),
                s_assign("p", e_null_coalesce(e_index(e_var("params"), e_var("at")), e_null())),
                s_if(
                    e_binop(e_binop(e_var("p"), BinOp::StrictEq, e_null()), BinOp::And, e_var("variadic")),
                    vec![
                        s_assign("p", e_index(e_var("params"), e_var("last"))),
                    ],
                    vec![],
                    None,
                ),
                s_if(
                    e_not(e_call("isset", vec![e_index(e_var("p"), e_str("t"))])),
                    vec![
                        s_continue(1),
                    ],
                    vec![],
                    None,
                ),
                s_assign("type", e_index(e_var("p"), e_str("t"))),
                s_assign("nullable", e_binop(e_index(e_var("type"), e_int(0)), BinOp::StrictEq, e_str("?"))),
                s_if(
                    e_binop(e_var("nullable"), BinOp::And, e_binop(e_var("value"), BinOp::StrictEq, e_null())),
                    vec![
                        s_continue(1),
                    ],
                    vec![],
                    None,
                ),
                s_assign("class", e_cast(CastType::String, e_call("strstr", vec![e_var("label"), e_str("::"), e_bool(true)]))),
                s_if(
                    e_var("nullable"),
                    vec![
                        s_assign("type", e_call("substr", vec![e_var("type"), e_int(1)])),
                    ],
                    vec![],
                    None,
                ),
                s_assign("members", e_ternary(e_binop(e_call("strpos", vec![e_var("type"), e_str("|")]), BinOp::StrictEq, e_bool(false)), e_array(vec![e_var("type")]), e_call("__elephc_refl_type_members", vec![e_var("type")]))),
                s_assign("fits", e_bool(false)),
                s_foreach(e_var("members"), None, "member", vec![
                    s_if(
                        e_call("__elephc_refl_has_type", vec![e_var("value"), e_var("member"), e_var("class")]),
                        vec![
                            s_assign("fits", e_bool(true)),
                            s_break(1),
                        ],
                        vec![],
                        None,
                    ),
                ]),
                s_if(
                    e_var("fits"),
                    vec![
                        s_continue(1),
                    ],
                    vec![],
                    None,
                ),
                s_assign("weak", e_call("__elephc_refl_weak", vec![e_var("value"), e_var("members")])),
                s_if(
                    e_binop(e_var("weak"), BinOp::StrictNotEq, e_null()),
                    vec![
                        s_assign("position", e_cast(CastType::Int, e_call("array_search", vec![e_var("key"), e_call("array_keys", vec![e_var("args")]), e_bool(true)]))),
                        s_if(
                            e_binop(e_not(e_call("isset", vec![e_index(e_var("p"), e_str("ref"))])), BinOp::And, e_binop(e_call("__elephc_refl_op_reference", vec![e_var("args"), e_var("position")]), BinOp::StrictNotEq, e_int(0))),
                            vec![
                                s_assign("args", e_call("array_merge", vec![e_call("array_merge", vec![e_call("array_slice", vec![e_var("args"), e_int(0), e_var("position")]), e_array_assoc(vec![(e_var("key"), e_index(e_var("weak"), e_int(0)))])]), e_call("array_slice", vec![e_var("args"), e_binop(e_var("position"), BinOp::Add, e_int(1))])])),
                            ],
                            vec![],
                            Some(vec![
                            s_array_assign("args", e_var("key"), e_index(e_var("weak"), e_int(0))),
                        ]),
                        ),
                        s_continue(1),
                    ],
                    vec![],
                    None,
                ),
                s_assign("shown", e_str("")),
                s_assign("word", e_str("")),
                s_foreach(e_call("str_split", vec![e_binop(e_call("__elephc_refl_dump_type", vec![e_index(e_var("p"), e_str("t"))]), BinOp::Concat, e_str(" "))]), None, "char", vec![
                    s_if(
                        e_binop(e_call("strpos", vec![e_str("?|&() "), e_var("char")]), BinOp::StrictEq, e_bool(false)),
                        vec![
                            s_assign("word", e_binop(e_var("word"), BinOp::Concat, e_var("char"))),
                            s_continue(1),
                        ],
                        vec![],
                        None,
                    ),
                    s_assign("shown", e_binop(e_var("shown"), BinOp::Concat, e_binop(e_call("__elephc_refl_relative", vec![e_var("word"), e_var("class")]), BinOp::Concat, e_var("char")))),
                    s_assign("word", e_str("")),
                ]),
                s_assign("refusal", e_new("TypeError", vec![e_binop(e_binop(e_binop(e_binop(e_binop(e_binop(e_binop(e_binop(e_binop(e_var("label"), BinOp::Concat, e_str("(): Argument #")), BinOp::Concat, e_binop(e_cast(CastType::Int, e_var("at")), BinOp::Add, e_int(1))), BinOp::Concat, e_ternary(e_call("isset", vec![e_index(e_var("p"), e_str("var"))]), e_str(""), e_binop(e_binop(e_str(" ($"), BinOp::Concat, e_index(e_var("p"), e_str("n"))), BinOp::Concat, e_str(")")))), BinOp::Concat, e_str(" must be of type ")), BinOp::Concat, e_call("rtrim", vec![e_var("shown")])), BinOp::Concat, e_str(", ")), BinOp::Concat, e_call("__elephc_refl_given", vec![e_var("value")])), BinOp::Concat, e_str(" given")), BinOp::Concat, e_ternary(e_binop(e_var("where"), BinOp::StrictEq, e_str("")), e_str(""), e_binop(e_str(", called"), BinOp::Concat, e_var("where"))))])),
                s_if(
                    e_not(e_var("list")),
                    vec![
                        s_assign("bound", e_array(vec![])),
                        s_foreach(e_var("params"), Some("i"), "p", vec![
                            s_if(
                                e_call("array_key_exists", vec![e_index(e_var("p"), e_str("n")), e_var("args")]),
                                vec![
                                    s_array_push("bound", e_index(e_var("args"), e_index(e_var("p"), e_str("n")))),
                                ],
                                vec![
                                (e_call("array_key_exists", vec![e_var("i"), e_var("args")]), vec![
                                    s_array_push("bound", e_index(e_var("args"), e_var("i"))),
                                ]),
                                (e_binop(e_binop(e_var("i"), BinOp::Lt, e_var("highest")), BinOp::And, e_call("isset", vec![e_index(e_var("p"), e_str("dv"))])), vec![
                                    s_array_push("bound", e_call("__elephc_refl_x_value", vec![e_index(e_var("p"), e_str("dv"))])),
                                ]),
                            ],
                                None,
                            ),
                            s_expr(e_call("unset", vec![e_index(e_var("args"), e_index(e_var("p"), e_str("n"))), e_index(e_var("args"), e_var("i"))])),
                        ]),
                        s_foreach(e_var("args"), Some("name"), "rest", vec![
                            s_if(
                                e_call("is_string", vec![e_var("name")]),
                                vec![
                                    s_array_assign("bound", e_var("name"), e_var("rest")),
                                ],
                                vec![],
                                Some(vec![
                                s_array_push("bound", e_var("rest")),
                            ]),
                            ),
                        ]),
                        s_assign("args", e_var("bound")),
                    ],
                    vec![],
                    None,
                ),
                s_expr(e_call("__elephc_refl_refuse_call", vec![e_var("refusal"), e_var("f"), e_var("label"), e_var("args"), e_var("site")])),
            ]),
            s_return(e_var("args")),
        ])
        .build()
}

/// `ReflectionFunctionAbstract` — transcribed from the PHP form.
fn decl_class_reflectionfunctionabstract() -> Stmt {
    class("ReflectionFunctionAbstract")
        .abstract_()
        .implements("Stringable")
        .implements("Reflector")
        .prop("name", TypeExpr::Str, None)
        .protected_prop("__f", t_mixed(), None)
        .protected_prop("__c", t_mixed(), Some(e_null()))
        .protected_prop("__closure", t_mixed(), Some(e_null()))
        .method(
            method("__clone")
                .private()
                .returns(TypeExpr::Void),
        )
        .method(
            method("inNamespace")
                .returns(TypeExpr::Bool)
                .body(vec![
                    s_return(e_binop(e_binop(e_call("strpos", vec![e_index(e_this_prop("__f"), e_str("n")), e_str("\\")]), BinOp::StrictNotEq, e_bool(false)), BinOp::And, e_binop(e_this_prop("__closure"), BinOp::StrictEq, e_null()))),
                ]),
        )
        .method(
            method("isClosure")
                .returns(TypeExpr::Bool)
                .body(vec![
                    s_return(e_binop(e_this_prop("__closure"), BinOp::StrictNotEq, e_null())),
                ]),
        )
        .method(
            method("isDeprecated")
                .returns(TypeExpr::Bool)
                .body(vec![
                    s_return(e_call("isset", vec![e_index(e_this_prop("__f"), e_str("depr"))])),
                ]),
        )
        .method(
            method("isInternal")
                .returns(TypeExpr::Bool)
                .body(vec![
                    s_return(e_call("isset", vec![e_index(e_this_prop("__f"), e_str("int"))])),
                ]),
        )
        .method(
            method("isUserDefined")
                .returns(TypeExpr::Bool)
                .body(vec![
                    s_return(e_not(e_call("isset", vec![e_index(e_this_prop("__f"), e_str("int"))]))),
                ]),
        )
        .method(
            method("isGenerator")
                .returns(TypeExpr::Bool)
                .body(vec![
                    s_return(e_call("isset", vec![e_index(e_this_prop("__f"), e_str("gen"))])),
                ]),
        )
        .method(
            method("isVariadic")
                .returns(TypeExpr::Bool)
                .body(vec![
                    s_return(e_call("isset", vec![e_index(e_this_prop("__f"), e_str("var"))])),
                ]),
        )
        .method(
            method("isStatic")
                .returns(TypeExpr::Bool)
                .body(vec![
                    s_return(e_binop(e_binop(e_null_coalesce(e_index(e_this_prop("__f"), e_str("flags")), e_int(0)), BinOp::BitAnd, e_int(16)), BinOp::StrictNotEq, e_int(0))),
                ]),
        )
        .method(
            method("getClosureThis")
                .returns(t_nullable(t_class("object")))
                .body(vec![
                    s_return(e_ternary(e_binop(e_this_prop("__closure"), BinOp::StrictEq, e_null()), e_null(), e_call("__elephc_refl_closure_this", vec![e_this_prop("__closure")]))),
                ]),
        )
        .method(
            method("getClosureScopeClass")
                .returns(t_nullable(t_class("ReflectionClass")))
                .body(vec![
                    s_if(
                        e_binop(e_this_prop("__closure"), BinOp::StrictEq, e_null()),
                        vec![
                            s_return(e_null()),
                        ],
                        vec![],
                        None,
                    ),
                    s_if(
                        e_binop(e_binop(e_this_prop("__c"), BinOp::StrictNotEq, e_null()), BinOp::And, e_not(e_instance_of(e_this(), "ReflectionMethod"))),
                        vec![
                            s_return(e_call("__elephc_refl_make_class", vec![e_index(e_this_prop("__c"), e_str("n"))])),
                        ],
                        vec![],
                        None,
                    ),
                    s_if(
                        e_call("isset", vec![e_index(e_this_prop("__f"), e_str("scope"))]),
                        vec![
                            s_return(e_call("__elephc_refl_make_class", vec![e_index(e_this_prop("__f"), e_str("scope"))])),
                        ],
                        vec![],
                        None,
                    ),
                    s_assign("object", e_call("__elephc_refl_closure_this", vec![e_this_prop("__closure")])),
                    s_return(e_ternary(e_binop(e_var("object"), BinOp::StrictEq, e_null()), e_null(), e_call("__elephc_refl_make_class", vec![e_call("get_class", vec![e_var("object")])]))),
                ]),
        )
        .method(
            method("getClosureCalledClass")
                .returns(t_nullable(t_class("ReflectionClass")))
                .body(vec![
                    s_if(
                        e_binop(e_this_prop("__closure"), BinOp::StrictEq, e_null()),
                        vec![
                            s_return(e_null()),
                        ],
                        vec![],
                        None,
                    ),
                    s_assign("object", e_call("__elephc_refl_closure_this", vec![e_this_prop("__closure")])),
                    s_if(
                        e_binop(e_var("object"), BinOp::StrictNotEq, e_null()),
                        vec![
                            s_return(e_call("__elephc_refl_make_class", vec![e_call("get_class", vec![e_var("object")])])),
                        ],
                        vec![],
                        None,
                    ),
                    s_assign("called", e_call("__elephc_refl_closure_part", vec![e_this_prop("__closure"), e_neg(e_int(3))])),
                    s_if(
                        e_binop(e_binop(e_call("__elephc_refl_closure_part", vec![e_this_prop("__closure"), e_neg(e_int(1))]), BinOp::StrictEq, e_int(1)), BinOp::And, e_call("isset", vec![e_index(e_call("__elephc_refl_closure_record", vec![e_this_prop("__closure")]), e_str("mg"))])),
                        vec![
                            s_assign("called", e_index(e_call("__elephc_refl_closure_captures", vec![e_this_prop("__closure")]), e_str("target"))),
                        ],
                        vec![],
                        None,
                    ),
                    s_return(e_ternary(e_binop(e_call("is_string", vec![e_var("called")]), BinOp::And, e_binop(e_call("__elephc_refl_class", vec![e_var("called")]), BinOp::StrictNotEq, e_null())), e_call("__elephc_refl_make_class", vec![e_var("called")]), e_method_call(e_this(), "getClosureScopeClass", vec![]))),
                ]),
        )
        .method(
            method("getClosureUsedVariables")
                .returns(t_array())
                .body(vec![
                    // PHP finds none in a generator, whose first instruction is not a binding.
                    s_return(e_ternary(e_method_call(e_this(), "isGenerator", vec![]), e_array(vec![]), e_method_call(e_this(), "__elephc_used", vec![]))),
                ]),
        )
        .method(
            method("__elephc_used")
                .protected()
                .returns(t_array())
                .body(vec![
                    s_if(
                        e_binop(e_binop(e_this_prop("__closure"), BinOp::StrictEq, e_null()), BinOp::Or, e_not(e_call("isset", vec![e_index(e_this_prop("__f"), e_str("use"))]))),
                        vec![
                            s_return(e_array(vec![])),
                        ],
                        vec![],
                        None,
                    ),
                    s_assign("captures", e_call("__elephc_refl_closure_captures", vec![e_this_prop("__closure")])),
                    s_assign("out", e_array(vec![])),
                    s_foreach(e_index(e_this_prop("__f"), e_str("use")), None, "name", vec![
                        s_if(
                            e_call("array_key_exists", vec![e_var("name"), e_var("captures")]),
                            vec![
                                s_array_assign("out", e_var("name"), e_index(e_var("captures"), e_var("name"))),
                            ],
                            vec![],
                            None,
                        ),
                    ]),
                    s_return(e_var("out")),
                ]),
        )
        .method(
            method("getDocComment")
                .returns(t_union(vec![TypeExpr::Str, TypeExpr::False]))
                .body(vec![
                    s_return(e_null_coalesce(e_index(e_this_prop("__f"), e_str("doc")), e_bool(false))),
                ]),
        )
        .method(
            method("getEndLine")
                .returns(t_union(vec![TypeExpr::Int, TypeExpr::False]))
                .body(vec![
                    s_return(e_ternary(e_call("isset", vec![e_index(e_this_prop("__f"), e_str("int"))]), e_bool(false), e_index(e_this_prop("__f"), e_str("to")))),
                ]),
        )
        .method(
            method("getExtension")
                .returns(t_nullable(t_class("ReflectionExtension")))
                .body(vec![
                    s_assign("name", e_method_call(e_this(), "getExtensionName", vec![])),
                    s_return(e_ternary(e_binop(e_var("name"), BinOp::StrictEq, e_bool(false)), e_null(), e_new("ReflectionExtension", vec![e_var("name")]))),
                ]),
        )
        .method(
            method("getExtensionName")
                .returns(t_union(vec![TypeExpr::Str, TypeExpr::False]))
                .body(vec![
                    s_return(e_null_coalesce(e_index(e_this_prop("__f"), e_str("ext")), e_null_coalesce(e_index(e_this_prop("__c"), e_str("ext")), e_bool(false)))),
                ]),
        )
        .method(
            method("getFileName")
                .returns(t_union(vec![TypeExpr::Str, TypeExpr::False]))
                .body(vec![
                    s_return(e_call("__elephc_refl_file", vec![e_this_prop("__f")])),
                ]),
        )
        .method(
            method("getName")
                .returns(TypeExpr::Str)
                .body(vec![
                    s_return(e_index(e_this_prop("__f"), e_str("n"))),
                ]),
        )
        .method(
            method("getNamespaceName")
                .returns(TypeExpr::Str)
                .body(vec![
                    s_assign("at", e_call("strrpos", vec![e_index(e_this_prop("__f"), e_str("n")), e_str("\\")])),
                    s_return(e_ternary(e_binop(e_binop(e_var("at"), BinOp::StrictEq, e_bool(false)), BinOp::Or, e_binop(e_this_prop("__closure"), BinOp::StrictNotEq, e_null())), e_str(""), e_call("substr", vec![e_index(e_this_prop("__f"), e_str("n")), e_int(0), e_var("at")]))),
                ]),
        )
        .method(
            method("getNumberOfParameters")
                .returns(TypeExpr::Int)
                .body(vec![
                    s_return(e_call("count", vec![e_null_coalesce(e_index(e_this_prop("__f"), e_str("p")), e_array(vec![]))])),
                ]),
        )
        .method(
            method("getNumberOfRequiredParameters")
                .returns(TypeExpr::Int)
                .body(vec![
                    s_return(e_index(e_this_prop("__f"), e_str("req"))),
                ]),
        )
        .method(
            method("getParameters")
                .returns(t_array())
                .body(vec![
                    s_assign("out", e_array(vec![])),
                    s_foreach(e_null_coalesce(e_index(e_this_prop("__f"), e_str("p")), e_array(vec![])), Some("i"), "p", vec![
                        s_array_push("out", e_static_call("ReflectionParameter", "__elephc_make", vec![e_this(), e_this_prop("__f"), e_this_prop("__c"), e_var("i")])),
                    ]),
                    s_return(e_var("out")),
                ]),
        )
        .method(
            method("getShortName")
                .returns(TypeExpr::Str)
                .body(vec![
                    s_assign("at", e_call("strrpos", vec![e_index(e_this_prop("__f"), e_str("n")), e_str("\\")])),
                    s_return(e_ternary(e_binop(e_binop(e_var("at"), BinOp::StrictEq, e_bool(false)), BinOp::Or, e_binop(e_this_prop("__closure"), BinOp::StrictNotEq, e_null())), e_index(e_this_prop("__f"), e_str("n")), e_call("substr", vec![e_index(e_this_prop("__f"), e_str("n")), e_binop(e_var("at"), BinOp::Add, e_int(1))]))),
                ]),
        )
        .method(
            method("getStartLine")
                .returns(t_union(vec![TypeExpr::Int, TypeExpr::False]))
                .body(vec![
                    s_return(e_ternary(e_call("isset", vec![e_index(e_this_prop("__f"), e_str("int"))]), e_bool(false), e_index(e_this_prop("__f"), e_str("from")))),
                ]),
        )
        .method(
            method("getStaticVariables")
                .returns(t_array())
                .body(vec![
                    s_assign("out", e_method_call(e_this(), "__elephc_used", vec![])),
                    s_foreach(e_null_coalesce(e_index(e_this_prop("__f"), e_str("stat")), e_array(vec![])), None, "item", vec![
                        s_array_assign("out", e_index(e_var("item"), e_int(0)), e_call("__elephc_refl_x_value", vec![e_index(e_var("item"), e_int(1))])),
                    ]),
                    s_return(e_var("out")),
                ]),
        )
        .method(
            method("returnsReference")
                .returns(TypeExpr::Bool)
                .body(vec![
                    s_return(e_call("isset", vec![e_index(e_this_prop("__f"), e_str("byref"))])),
                ]),
        )
        .method(
            method("hasReturnType")
                .returns(TypeExpr::Bool)
                .body(vec![
                    s_return(e_call("isset", vec![e_index(e_this_prop("__f"), e_str("ret"))])),
                ]),
        )
        .method(
            method("getReturnType")
                .returns(t_nullable(t_class("ReflectionType")))
                .body(vec![
                    s_return(e_call("__elephc_refl_type", vec![e_null_coalesce(e_index(e_this_prop("__f"), e_str("ret")), e_null())])),
                ]),
        )
        .method(
            method("hasTentativeReturnType")
                .returns(TypeExpr::Bool)
                .body(vec![
                    s_return(e_call("isset", vec![e_index(e_this_prop("__f"), e_str("tent"))])),
                ]),
        )
        .method(
            method("getTentativeReturnType")
                .returns(t_nullable(t_class("ReflectionType")))
                .body(vec![
                    s_return(e_call("__elephc_refl_type", vec![e_null_coalesce(e_index(e_this_prop("__f"), e_str("tent")), e_null())])),
                ]),
        )
        .method(
            method("getAttributes")
                .param_default("name", t_nullable(TypeExpr::Str), e_null())
                .param_default("flags", TypeExpr::Int, e_int(0))
                .returns(t_array())
                .body(vec![
                    s_return(e_call("__elephc_refl_attributes", vec![e_null_coalesce(e_index(e_this_prop("__f"), e_str("attr")), e_null()), e_ternary(e_binop(e_binop(e_this_prop("__c"), BinOp::StrictEq, e_null()), BinOp::Or, e_binop(e_binop(e_this_prop("__closure"), BinOp::StrictNotEq, e_null()), BinOp::And, e_call("str_starts_with", vec![e_index(e_this_prop("__f"), e_str("n")), e_str("{closure")]))), e_int(2), e_int(4)), e_var("name"), e_var("flags")])),
                ]),
        )
        .method(
            method("__elephc_record")
                .returns(t_mixed())
                .body(vec![
                    s_return(e_this_prop("__f")),
                ]),
        )
        .method(
            method("__elephc_scope")
                .returns(t_mixed())
                .body(vec![
                    s_return(e_this_prop("__c")),
                ]),
        )
        .build()
}

/// `__elephc_refl_run_compare` — transcribed from the PHP form.
fn decl_fn_elephc_refl_run_compare() -> Stmt {
    function("__elephc_refl_run_compare")
        .param("a", t_mixed())
        .param("b", t_mixed())
        .param("how", t_mixed())
        .returns(TypeExpr::Int)
        .body(vec![
            s_if(
                e_binop(e_call("is_int", vec![e_var("how")]), BinOp::And, e_binop(e_var("how"), BinOp::Lt, e_int(0))),
                vec![
                    s_return(e_call("__elephc_refl_run_compare", vec![e_var("b"), e_var("a"), e_neg(e_var("how"))])),
                ],
                vec![],
                None,
            ),
            s_if(
                e_binop(e_var("how"), BinOp::StrictEq, e_int(1)),
                vec![
                    s_return(e_binop(e_var("a"), BinOp::Spaceship, e_var("b"))),
                ],
                vec![],
                None,
            ),
            s_if(
                e_binop(e_var("how"), BinOp::StrictEq, e_int(2)),
                vec![
                    s_return(e_binop(e_cast(CastType::Float, e_var("a")), BinOp::Spaceship, e_cast(CastType::Float, e_var("b")))),
                ],
                vec![],
                None,
            ),
            s_if(
                e_binop(e_var("how"), BinOp::StrictEq, e_int(3)),
                vec![
                    s_return(e_call("strnatcmp", vec![e_cast(CastType::String, e_var("a")), e_cast(CastType::String, e_var("b"))])),
                ],
                vec![],
                None,
            ),
            s_if(
                e_binop(e_var("how"), BinOp::StrictEq, e_int(4)),
                vec![
                    s_return(e_call("strnatcasecmp", vec![e_cast(CastType::String, e_var("a")), e_cast(CastType::String, e_var("b"))])),
                ],
                vec![],
                None,
            ),
            s_if(
                e_binop(e_var("how"), BinOp::StrictEq, e_int(5)),
                vec![
                    s_return(e_call("strcmp", vec![e_cast(CastType::String, e_var("a")), e_cast(CastType::String, e_var("b"))])),
                ],
                vec![],
                None,
            ),
            s_if(
                e_binop(e_var("how"), BinOp::StrictEq, e_int(6)),
                vec![
                    s_return(e_call("strcasecmp", vec![e_cast(CastType::String, e_var("a")), e_cast(CastType::String, e_var("b"))])),
                ],
                vec![],
                None,
            ),
            s_if(
                e_binop(e_var("how"), BinOp::StrictEq, e_int(7)),
                vec![
                    s_return(e_call("strcoll", vec![e_cast(CastType::String, e_var("a")), e_cast(CastType::String, e_var("b"))])),
                ],
                vec![],
                None,
            ),
            s_return(e_cast(CastType::Int, e_closure_call("how", vec![e_var("a"), e_var("b")]))),
        ])
        .build()
}

/// `__elephc_refl_run_order` — transcribed from the PHP form.
fn decl_fn_elephc_refl_run_order() -> Stmt {
    function("__elephc_refl_run_order")
        .param("flags", TypeExpr::Int)
        .returns(TypeExpr::Int)
        .body(vec![
            s_assign("case", e_binop(e_binop(e_var("flags"), BinOp::BitAnd, e_const("SORT_FLAG_CASE")), BinOp::StrictNotEq, e_int(0))),
            s_switch(e_ternary(e_var("case"), e_binop(e_var("flags"), BinOp::Sub, e_const("SORT_FLAG_CASE")), e_var("flags")), vec![
                (vec![e_const("SORT_NUMERIC")], vec![
                    s_return(e_int(2)),
                ]),
                (vec![e_const("SORT_STRING")], vec![
                    s_return(e_ternary(e_var("case"), e_int(6), e_int(5))),
                ]),
                (vec![e_const("SORT_LOCALE_STRING")], vec![
                    s_return(e_int(7)),
                ]),
                (vec![e_const("SORT_NATURAL")], vec![
                    s_return(e_ternary(e_var("case"), e_int(4), e_int(3))),
                ]),
            ], None),
            s_return(e_int(1)),
        ])
        .build()
}

/// `__elephc_refl_run_reordered` — transcribed from the PHP form.
fn decl_fn_elephc_refl_run_reordered() -> Stmt {
    function("__elephc_refl_run_reordered")
        .param("array", t_array())
        .param("keys", t_array())
        .param("named", TypeExpr::Bool)
        .returns(t_array())
        .body(vec![
            s_assign("positions", e_array(vec![])),
            s_foreach(e_var("array"), Some("key"), "value", vec![
                s_array_assign("positions", e_var("key"), e_call("count", vec![e_var("positions")])),
            ]),
            s_assign("out", e_array(vec![])),
            s_assign("next", e_int(0)),
            s_foreach(e_var("keys"), None, "key", vec![
                s_assign("to", e_ternary(e_var("named"), e_var("key"), e_post_inc("next"))),
                s_if(
                    e_binop(e_call("__elephc_refl_op_reference", vec![e_var("array"), e_index(e_var("positions"), e_var("key"))]), BinOp::StrictNotEq, e_int(0)),
                    vec![
                        s_synthetic(vec![
                            s_ref_assign("__elephc_ref_source_936_75#gen", e_index(e_var("array"), e_var("key"))),
                            s_array_assign("out", e_var("to"), e_reference(e_var("__elephc_ref_source_936_75#gen"))),
                            s_expr(e_call("unset", vec![e_var("__elephc_ref_source_936_75#gen")])),
                        ]),
                    ],
                    vec![],
                    Some(vec![
                    s_array_assign("out", e_var("to"), e_index(e_var("array"), e_var("key"))),
                ]),
                ),
            ]),
            s_return(e_var("out")),
        ])
        .build()
}

/// `__elephc_refl_run_ordered` — transcribed from the PHP form.
fn decl_fn_elephc_refl_run_ordered() -> Stmt {
    function("__elephc_refl_run_ordered")
        .param("array", t_array())
        .param("how", t_mixed())
        .param_default("named", TypeExpr::Bool, e_bool(true))
        .returns(t_array())
        .body(vec![
            s_assign("keys", e_call("array_keys", vec![e_var("array")])),
            s_assign("total", e_call("count", vec![e_var("keys")])),
            s_for(Some(s_assign("width", e_int(1))), Some(e_binop(e_var("width"), BinOp::Lt, e_var("total"))), Some(s_assign("width", e_binop(e_var("width"), BinOp::Mul, e_int(2)))), vec![
                s_assign("merged", e_array(vec![])),
                s_for(Some(s_assign("start", e_int(0))), Some(e_binop(e_var("start"), BinOp::Lt, e_var("total"))), Some(s_assign("start", e_binop(e_var("start"), BinOp::Add, e_binop(e_int(2), BinOp::Mul, e_var("width"))))), vec![
                    s_assign("left", e_var("start")),
                    s_assign("middle", e_call("min", vec![e_binop(e_var("start"), BinOp::Add, e_var("width")), e_var("total")])),
                    s_assign("right", e_var("middle")),
                    s_assign("end", e_call("min", vec![e_binop(e_var("start"), BinOp::Add, e_binop(e_int(2), BinOp::Mul, e_var("width"))), e_var("total")])),
                    s_while(e_binop(e_binop(e_var("left"), BinOp::Lt, e_var("middle")), BinOp::Or, e_binop(e_var("right"), BinOp::Lt, e_var("end"))), vec![
                        s_if(
                            e_binop(e_binop(e_var("right"), BinOp::GtEq, e_var("end")), BinOp::Or, e_binop(e_binop(e_var("left"), BinOp::Lt, e_var("middle")), BinOp::And, e_binop(e_call("__elephc_refl_run_compare", vec![e_index(e_var("array"), e_index(e_var("keys"), e_var("left"))), e_index(e_var("array"), e_index(e_var("keys"), e_var("right"))), e_var("how")]), BinOp::LtEq, e_int(0)))),
                            vec![
                                s_array_push("merged", e_index(e_var("keys"), e_post_inc("left"))),
                            ],
                            vec![],
                            Some(vec![
                            s_array_push("merged", e_index(e_var("keys"), e_post_inc("right"))),
                        ]),
                        ),
                    ]),
                ]),
                s_assign("keys", e_var("merged")),
            ]),
            s_return(e_call("__elephc_refl_run_reordered", vec![e_var("array"), e_var("keys"), e_var("named")])),
        ])
        .build()
}

/// `__elephc_refl_run_sort` — transcribed from the PHP form.
fn decl_fn_elephc_refl_run_sort() -> Stmt {
    function("__elephc_refl_run_sort")
        .param_by_ref("array", Some(t_array()))
        .param_default("flags", TypeExpr::Int, e_const("SORT_REGULAR"))
        .returns(TypeExpr::Bool)
        .body(vec![
            s_assign("how", e_call("__elephc_refl_run_order", vec![e_var("flags")])),
            s_if(
                e_binop(e_var("how"), BinOp::StrictEq, e_int(1)),
                vec![
                    s_return(e_call("sort", vec![e_var("array")])),
                ],
                vec![],
                None,
            ),
            s_assign("array", e_call("__elephc_refl_run_ordered", vec![e_var("array"), e_var("how"), e_bool(false)])),
            s_return(e_bool(true)),
        ])
        .build()
}

/// `__elephc_refl_run_rsort` — transcribed from the PHP form.
fn decl_fn_elephc_refl_run_rsort() -> Stmt {
    function("__elephc_refl_run_rsort")
        .param_by_ref("array", Some(t_array()))
        .param_default("flags", TypeExpr::Int, e_const("SORT_REGULAR"))
        .returns(TypeExpr::Bool)
        .body(vec![
            s_assign("how", e_call("__elephc_refl_run_order", vec![e_var("flags")])),
            s_if(
                e_binop(e_var("how"), BinOp::StrictEq, e_int(1)),
                vec![
                    s_return(e_call("rsort", vec![e_var("array")])),
                ],
                vec![],
                None,
            ),
            s_assign("array", e_call("__elephc_refl_run_ordered", vec![e_var("array"), e_neg(e_var("how")), e_bool(false)])),
            s_return(e_bool(true)),
        ])
        .build()
}

/// `__elephc_refl_run_asort` — transcribed from the PHP form.
fn decl_fn_elephc_refl_run_asort() -> Stmt {
    function("__elephc_refl_run_asort")
        .param_by_ref("array", Some(t_array()))
        .param_default("flags", TypeExpr::Int, e_const("SORT_REGULAR"))
        .returns(TypeExpr::Bool)
        .body(vec![
            s_assign("array", e_call("__elephc_refl_run_ordered", vec![e_var("array"), e_call("__elephc_refl_run_order", vec![e_var("flags")])])),
            s_return(e_bool(true)),
        ])
        .build()
}

/// `__elephc_refl_run_arsort` — transcribed from the PHP form.
fn decl_fn_elephc_refl_run_arsort() -> Stmt {
    function("__elephc_refl_run_arsort")
        .param_by_ref("array", Some(t_array()))
        .param_default("flags", TypeExpr::Int, e_const("SORT_REGULAR"))
        .returns(TypeExpr::Bool)
        .body(vec![
            s_assign("array", e_call("__elephc_refl_run_ordered", vec![e_var("array"), e_neg(e_call("__elephc_refl_run_order", vec![e_var("flags")]))])),
            s_return(e_bool(true)),
        ])
        .build()
}

/// `__elephc_refl_run_ksort` — transcribed from the PHP form.
fn decl_fn_elephc_refl_run_ksort() -> Stmt {
    function("__elephc_refl_run_ksort")
        .param_by_ref("array", Some(t_array()))
        .param_default("flags", TypeExpr::Int, e_const("SORT_REGULAR"))
        .returns(TypeExpr::Bool)
        .body(vec![
            s_return(e_call("ksort", vec![e_var("array"), e_var("flags")])),
        ])
        .build()
}

/// `__elephc_refl_run_krsort` — transcribed from the PHP form.
fn decl_fn_elephc_refl_run_krsort() -> Stmt {
    function("__elephc_refl_run_krsort")
        .param_by_ref("array", Some(t_array()))
        .param_default("flags", TypeExpr::Int, e_const("SORT_REGULAR"))
        .returns(TypeExpr::Bool)
        .body(vec![
            s_return(e_call("krsort", vec![e_var("array"), e_var("flags")])),
        ])
        .build()
}

/// `__elephc_refl_run_usort` — transcribed from the PHP form.
fn decl_fn_elephc_refl_run_usort() -> Stmt {
    function("__elephc_refl_run_usort")
        .param_by_ref("array", Some(t_array()))
        .param("callback", t_class("callable"))
        .returns(TypeExpr::Bool)
        .body(vec![
            s_assign("array", e_call("__elephc_refl_run_ordered", vec![e_var("array"), e_var("callback"), e_bool(false)])),
            s_return(e_bool(true)),
        ])
        .build()
}

/// `__elephc_refl_run_uasort` — transcribed from the PHP form.
fn decl_fn_elephc_refl_run_uasort() -> Stmt {
    function("__elephc_refl_run_uasort")
        .param_by_ref("array", Some(t_array()))
        .param("callback", t_class("callable"))
        .returns(TypeExpr::Bool)
        .body(vec![
            s_assign("array", e_call("__elephc_refl_run_ordered", vec![e_var("array"), e_var("callback")])),
            s_return(e_bool(true)),
        ])
        .build()
}

/// `__elephc_refl_run_uksort` — transcribed from the PHP form.
fn decl_fn_elephc_refl_run_uksort() -> Stmt {
    function("__elephc_refl_run_uksort")
        .param_by_ref("array", Some(t_array()))
        .param("callback", t_class("callable"))
        .returns(TypeExpr::Bool)
        .body(vec![
            s_assign("keys", e_call("array_keys", vec![e_var("array")])),
            s_expr(e_call("usort", vec![e_var("keys"), e_var("callback")])),
            s_assign("array", e_call("__elephc_refl_run_reordered", vec![e_var("array"), e_var("keys"), e_bool(true)])),
            s_return(e_bool(true)),
        ])
        .build()
}

/// `__elephc_refl_run_natsort` — transcribed from the PHP form.
fn decl_fn_elephc_refl_run_natsort() -> Stmt {
    function("__elephc_refl_run_natsort")
        .param_by_ref("array", Some(t_array()))
        .returns(TypeExpr::Bool)
        .body(vec![
            s_assign("array", e_call("__elephc_refl_run_ordered", vec![e_var("array"), e_int(3)])),
            s_return(e_bool(true)),
        ])
        .build()
}

/// `__elephc_refl_run_natcasesort` — transcribed from the PHP form.
fn decl_fn_elephc_refl_run_natcasesort() -> Stmt {
    function("__elephc_refl_run_natcasesort")
        .param_by_ref("array", Some(t_array()))
        .returns(TypeExpr::Bool)
        .body(vec![
            s_assign("array", e_call("__elephc_refl_run_ordered", vec![e_var("array"), e_int(4)])),
            s_return(e_bool(true)),
        ])
        .build()
}

/// `__elephc_refl_run_shuffle` — transcribed from the PHP form.
fn decl_fn_elephc_refl_run_shuffle() -> Stmt {
    function("__elephc_refl_run_shuffle")
        .param_by_ref("array", Some(t_array()))
        .returns(TypeExpr::Bool)
        .body(vec![
            s_assign("keys", e_call("array_keys", vec![e_var("array")])),
            s_for(Some(s_assign("i", e_binop(e_call("count", vec![e_var("keys")]), BinOp::Sub, e_int(1)))), Some(e_binop(e_var("i"), BinOp::Gt, e_int(0))), Some(s_expr(e_post_dec("i"))), vec![
                s_assign("j", e_call("random_int", vec![e_int(0), e_var("i")])),
                s_assign("key", e_index(e_var("keys"), e_var("i"))),
                s_array_assign("keys", e_var("i"), e_index(e_var("keys"), e_var("j"))),
                s_array_assign("keys", e_var("j"), e_var("key")),
            ]),
            s_assign("array", e_call("__elephc_refl_run_reordered", vec![e_var("array"), e_var("keys"), e_bool(false)])),
            s_return(e_bool(true)),
        ])
        .build()
}

/// `__elephc_refl_run_array_pop` — transcribed from the PHP form.
fn decl_fn_elephc_refl_run_array_pop() -> Stmt {
    function("__elephc_refl_run_array_pop")
        .param_by_ref("array", Some(t_array()))
        .returns(t_mixed())
        .body(vec![
            s_return(e_call("array_pop", vec![e_var("array")])),
        ])
        .build()
}

/// `__elephc_refl_run_array_shift` — transcribed from the PHP form.
fn decl_fn_elephc_refl_run_array_shift() -> Stmt {
    function("__elephc_refl_run_array_shift")
        .param_by_ref("array", Some(t_array()))
        .returns(t_mixed())
        .body(vec![
            s_return(e_call("array_shift", vec![e_var("array")])),
        ])
        .build()
}

/// `__elephc_refl_run_array_push` — transcribed from the PHP form.
fn decl_fn_elephc_refl_run_array_push() -> Stmt {
    function("__elephc_refl_run_array_push")
        .param_by_ref("array", Some(t_array()))
        .variadic("values", Some(t_mixed()))
        .returns(TypeExpr::Int)
        .body(vec![
            s_foreach(e_var("values"), None, "value", vec![
                s_array_push("array", e_var("value")),
            ]),
            s_return(e_call("count", vec![e_var("array")])),
        ])
        .build()
}

/// `__elephc_refl_run_array_unshift` — transcribed from the PHP form.
fn decl_fn_elephc_refl_run_array_unshift() -> Stmt {
    function("__elephc_refl_run_array_unshift")
        .param_by_ref("array", Some(t_array()))
        .variadic("values", Some(t_mixed()))
        .returns(TypeExpr::Int)
        .body(vec![
            s_assign("moved", e_array(vec![])),
            s_foreach(e_var("values"), None, "value", vec![
                s_array_push("moved", e_var("value")),
            ]),
            s_assign("out", e_call("array_merge", vec![e_var("moved"), e_var("array")])),
            s_assign("array", e_var("out")),
            s_return(e_call("count", vec![e_var("out")])),
        ])
        .build()
}

/// `__elephc_refl_run_count` — transcribed from the PHP form.
fn decl_fn_elephc_refl_run_count() -> Stmt {
    function("__elephc_refl_run_count")
        .param("value", t_union(vec![t_class("Countable"), t_array()]))
        .param_default("mode", TypeExpr::Int, e_const("COUNT_NORMAL"))
        .returns(TypeExpr::Int)
        .body(vec![
            s_assign("total", e_call("count", vec![e_var("value")])),
            s_if(
                e_binop(e_binop(e_var("mode"), BinOp::StrictEq, e_const("COUNT_RECURSIVE")), BinOp::And, e_call("is_array", vec![e_var("value")])),
                vec![
                    s_foreach(e_var("value"), None, "item", vec![
                        s_if(
                            e_call("is_array", vec![e_var("item")]),
                            vec![
                                s_assign("total", e_binop(e_var("total"), BinOp::Add, e_call("__elephc_refl_run_count", vec![e_var("item"), e_var("mode")]))),
                            ],
                            vec![],
                            None,
                        ),
                    ]),
                ],
                vec![],
                None,
            ),
            s_return(e_var("total")),
        ])
        .build()
}

/// `__elephc_refl_run_max` — transcribed from the PHP form.
fn decl_fn_elephc_refl_run_max() -> Stmt {
    function("__elephc_refl_run_max")
        .variadic("values", Some(t_mixed()))
        .returns(t_mixed())
        .body(vec![
            s_return(e_call("__elephc_refl_run_extreme", vec![e_var("values"), e_int(1)])),
        ])
        .build()
}

/// `__elephc_refl_run_min` — transcribed from the PHP form.
fn decl_fn_elephc_refl_run_min() -> Stmt {
    function("__elephc_refl_run_min")
        .variadic("values", Some(t_mixed()))
        .returns(t_mixed())
        .body(vec![
            s_return(e_call("__elephc_refl_run_extreme", vec![e_var("values"), e_neg(e_int(1))])),
        ])
        .build()
}

/// `__elephc_refl_run_extreme` — transcribed from the PHP form.
fn decl_fn_elephc_refl_run_extreme() -> Stmt {
    function("__elephc_refl_run_extreme")
        .param("values", t_array())
        .param("sign", TypeExpr::Int)
        .returns(t_mixed())
        .body(vec![
            s_if(
                e_binop(e_call("count", vec![e_var("values")]), BinOp::StrictEq, e_int(1)),
                vec![
                    s_assign("list", e_index(e_var("values"), e_int(0))),
                    s_assign("name", e_ternary(e_binop(e_var("sign"), BinOp::StrictEq, e_int(1)), e_str("max"), e_str("min"))),
                    s_if(
                        e_not(e_call("is_array", vec![e_var("list")])),
                        vec![
                            s_throw(e_new("TypeError", vec![e_binop(e_binop(e_binop(e_var("name"), BinOp::Concat, e_str("(): Argument #1 ($value) must be of type array, ")), BinOp::Concat, e_call("get_debug_type", vec![e_var("list")])), BinOp::Concat, e_str(" given"))])),
                        ],
                        vec![],
                        None,
                    ),
                    s_if(
                        e_binop(e_var("list"), BinOp::StrictEq, e_array(vec![])),
                        vec![
                            s_throw(e_new("ValueError", vec![e_binop(e_var("name"), BinOp::Concat, e_str("(): Argument #1 ($value) must contain at least one element"))])),
                        ],
                        vec![],
                        None,
                    ),
                    s_assign("values", e_var("list")),
                ],
                vec![],
                None,
            ),
            s_assign("best", e_null()),
            s_assign("first", e_bool(true)),
            s_foreach(e_var("values"), None, "value", vec![
                s_if(
                    e_binop(e_var("first"), BinOp::Or, e_binop(e_binop(e_var("value"), BinOp::Spaceship, e_var("best")), BinOp::StrictEq, e_var("sign"))),
                    vec![
                        s_assign("best", e_var("value")),
                        s_assign("first", e_bool(false)),
                    ],
                    vec![],
                    None,
                ),
            ]),
            s_return(e_var("best")),
        ])
        .build()
}

/// `__elephc_refl_run` — transcribed from the PHP form.
fn decl_fn_elephc_refl_run() -> Stmt {
    function("__elephc_refl_run")
        .param("name", TypeExpr::Str)
        .returns(t_mixed())
        .body(vec![
            s_switch(e_var("name"), vec![
                (vec![e_str("sort")], vec![
                    s_return(e_function_closure("__elephc_refl_run_sort")),
                ]),
                (vec![e_str("rsort")], vec![
                    s_return(e_function_closure("__elephc_refl_run_rsort")),
                ]),
                (vec![e_str("asort")], vec![
                    s_return(e_function_closure("__elephc_refl_run_asort")),
                ]),
                (vec![e_str("arsort")], vec![
                    s_return(e_function_closure("__elephc_refl_run_arsort")),
                ]),
                (vec![e_str("ksort")], vec![
                    s_return(e_function_closure("__elephc_refl_run_ksort")),
                ]),
                (vec![e_str("krsort")], vec![
                    s_return(e_function_closure("__elephc_refl_run_krsort")),
                ]),
                (vec![e_str("usort")], vec![
                    s_return(e_function_closure("__elephc_refl_run_usort")),
                ]),
                (vec![e_str("uasort")], vec![
                    s_return(e_function_closure("__elephc_refl_run_uasort")),
                ]),
                (vec![e_str("uksort")], vec![
                    s_return(e_function_closure("__elephc_refl_run_uksort")),
                ]),
                (vec![e_str("natsort")], vec![
                    s_return(e_function_closure("__elephc_refl_run_natsort")),
                ]),
                (vec![e_str("natcasesort")], vec![
                    s_return(e_function_closure("__elephc_refl_run_natcasesort")),
                ]),
                (vec![e_str("shuffle")], vec![
                    s_return(e_function_closure("__elephc_refl_run_shuffle")),
                ]),
                (vec![e_str("array_pop")], vec![
                    s_return(e_function_closure("__elephc_refl_run_array_pop")),
                ]),
                (vec![e_str("array_shift")], vec![
                    s_return(e_function_closure("__elephc_refl_run_array_shift")),
                ]),
                (vec![e_str("array_push")], vec![
                    s_return(e_function_closure("__elephc_refl_run_array_push")),
                ]),
                (vec![e_str("array_unshift")], vec![
                    s_return(e_function_closure("__elephc_refl_run_array_unshift")),
                ]),
                (vec![e_str("count")], vec![
                    s_return(e_function_closure("__elephc_refl_run_count")),
                ]),
                (vec![e_str("max")], vec![
                    s_return(e_function_closure("__elephc_refl_run_max")),
                ]),
                (vec![e_str("min")], vec![
                    s_return(e_function_closure("__elephc_refl_run_min")),
                ]),
            ], None),
            s_return(e_var("name")),
        ])
        .build()
}

/// `ReflectionFunction` — transcribed from the PHP form.
fn decl_class_reflectionfunction() -> Stmt {
    class("ReflectionFunction")
        .extends("ReflectionFunctionAbstract")
        .constant("IS_DEPRECATED", e_int(2048))
        .constant_type(TypeExpr::Int)
        .method(
            method("__construct")
                .param("function", t_mixed())
                .param_attr_with("__ElephcType", vec![e_str("Closure|string")])
                .body(vec![
                    s_if(
                        e_instance_of(e_var("function"), "Closure"),
                        vec![
                            s_assign("target", e_call("__elephc_refl_closure_target", vec![e_var("function")])),
                            s_prop_assign(e_this(), "__closure", e_var("function")),
                            s_prop_assign(e_this(), "__f", e_index(e_var("target"), e_int(0))),
                            s_prop_assign(e_this(), "__c", e_index(e_var("target"), e_int(1))),
                            s_prop_assign(e_this(), "name", e_index(e_this_prop("__f"), e_str("n"))),
                            s_return_void(),
                        ],
                        vec![],
                        None,
                    ),
                    s_if(
                        e_call("is_object", vec![e_var("function")]),
                        vec![
                            s_throw(e_new("TypeError", vec![e_binop(e_binop(e_str("ReflectionFunction::__construct(): Argument #1 ($function) must be of type Closure|string, "), BinOp::Concat, e_call("get_debug_type", vec![e_var("function")])), BinOp::Concat, e_str(" given"))])),
                        ],
                        vec![],
                        None,
                    ),
                    s_assign("function", e_cast(CastType::String, e_call("__elephc_refl_arg", vec![e_var("function"), e_str("Closure|string"), e_str("ReflectionFunction::__construct"), e_int(1), e_str("function")]))),
                    s_assign("key", e_call("ltrim", vec![e_call("strtolower", vec![e_var("function")]), e_str("\\")])),
                    s_assign("f", e_call("__elephc_refl_record", vec![e_binop(e_var("key"), BinOp::Concat, e_str("()"))])),
                    s_if(
                        e_binop(e_var("f"), BinOp::StrictEq, e_null()),
                        vec![
                            s_throw(e_new("ReflectionException", vec![e_binop(e_binop(e_str("Function "), BinOp::Concat, e_call("ltrim", vec![e_var("function"), e_str("\\")])), BinOp::Concat, e_str("() does not exist"))])),
                        ],
                        vec![],
                        None,
                    ),
                    s_prop_assign(e_this(), "__f", e_var("f")),
                    s_prop_assign(e_this(), "name", e_index(e_var("f"), e_str("n"))),
                ]),
        )
        .method(
            method("__toString")
                .returns(TypeExpr::Str)
                .body(vec![
                    s_return(e_call("__elephc_refl_function_text", vec![e_this_prop("__f"), e_this_prop("__c"), e_this_prop("__c"), e_str(""), e_ternary(e_binop(e_this_prop("__closure"), BinOp::StrictEq, e_null()), e_null(), e_method_call(e_this(), "getStaticVariables", vec![]))])),
                ]),
        )
        .method(
            method("__elephc_known")
                .param("f", t_mixed())
                .returns(TypeExpr::Void)
                .body(vec![
                    s_prop_assign(e_this(), "__f", e_var("f")),
                    s_prop_assign(e_this(), "name", e_index(e_var("f"), e_str("n"))),
                ]),
        )
        .method(
            method("isAnonymous")
                .returns(TypeExpr::Bool)
                .body(vec![
                    s_return(e_binop(e_call("strncmp", vec![e_index(e_this_prop("__f"), e_str("n")), e_str("{closure"), e_int(8)]), BinOp::StrictEq, e_int(0))),
                ]),
        )
        .method(
            method("isDisabled")
                .attributed(attr("\\Deprecated", vec![e_named_arg("since", e_str("8.0")), e_named_arg("message", e_str("as ReflectionFunction can no longer be constructed for disabled functions"))]))
                .returns(TypeExpr::Bool)
                .body(vec![
                    s_expr(e_call("__elephc_builtin_deprecated", vec![e_str("Method ReflectionFunction::isDisabled() is deprecated since 8.0, as ReflectionFunction can no longer be constructed for disabled functions")])),
                    s_return(e_bool(false)),
                ]),
        )
        .method(
            method("invoke")
                .variadic("args", Some(t_mixed()))
                .returns(t_mixed())
                .body(vec![
                    s_return(e_method_call(e_this(), "invokeArgs", vec![e_var("args")])),
                ]),
        )
        .method(
            method("invokeArgs")
                .param_default("args", t_array(), e_array(vec![]))
                .returns(t_mixed())
                .body(vec![
                    s_if(
                        e_binop(e_call("func_num_args", vec![]), BinOp::StrictEq, e_int(0)),
                        vec![
                            s_throw(e_new("ArgumentCountError", vec![e_str("ReflectionFunction::invokeArgs() expects exactly 1 argument, 0 given")])),
                        ],
                        vec![],
                        None,
                    ),
                    s_assign("args", e_call("__elephc_refl_bind", vec![e_this_prop("__f"), e_index(e_this_prop("__f"), e_str("n")), e_var("args"), e_int(0)])),
                    s_if(
                        e_binop(e_this_prop("__closure"), BinOp::StrictNotEq, e_null()),
                        vec![
                            s_assign("f", e_this_prop("__closure")),
                            s_return(e_closure_call("f", vec![e_spread(e_var("args"))])),
                        ],
                        vec![],
                        None,
                    ),
                    s_assign("f", e_method_call(e_this(), "__elephc_target", vec![])),
                    s_if(
                        e_binop(e_not(e_call("isset", vec![e_index(e_this_prop("__f"), e_str("int"))])), BinOp::Or, e_not(e_call("array_is_list", vec![e_var("args")]))),
                        vec![
                            s_return(e_closure_call("f", vec![e_spread(e_var("args"))])),
                        ],
                        vec![],
                        None,
                    ),
                    s_foreach(e_null_coalesce(e_index(e_this_prop("__f"), e_str("p")), e_array(vec![])), None, "p", vec![
                        s_if(
                            e_call("isset", vec![e_index(e_var("p"), e_str("ref"))]),
                            vec![
                                s_return(e_closure_call("f", vec![e_spread(e_var("args"))])),
                            ],
                            vec![],
                            None,
                        ),
                    ]),
                    s_switch(e_call("count", vec![e_var("args")]), vec![
                        (vec![e_int(0)], vec![
                            s_return(e_closure_call("f", vec![])),
                        ]),
                        (vec![e_int(1)], vec![
                            s_return(e_closure_call("f", vec![e_index(e_var("args"), e_int(0))])),
                        ]),
                        (vec![e_int(2)], vec![
                            s_return(e_closure_call("f", vec![e_index(e_var("args"), e_int(0)), e_index(e_var("args"), e_int(1))])),
                        ]),
                        (vec![e_int(3)], vec![
                            s_return(e_closure_call("f", vec![e_index(e_var("args"), e_int(0)), e_index(e_var("args"), e_int(1)), e_index(e_var("args"), e_int(2))])),
                        ]),
                        (vec![e_int(4)], vec![
                            s_return(e_closure_call("f", vec![e_index(e_var("args"), e_int(0)), e_index(e_var("args"), e_int(1)), e_index(e_var("args"), e_int(2)), e_index(e_var("args"), e_int(3))])),
                        ]),
                        (vec![e_int(5)], vec![
                            s_return(e_closure_call("f", vec![e_index(e_var("args"), e_int(0)), e_index(e_var("args"), e_int(1)), e_index(e_var("args"), e_int(2)), e_index(e_var("args"), e_int(3)), e_index(e_var("args"), e_int(4))])),
                        ]),
                        (vec![e_int(6)], vec![
                            s_return(e_closure_call("f", vec![e_index(e_var("args"), e_int(0)), e_index(e_var("args"), e_int(1)), e_index(e_var("args"), e_int(2)), e_index(e_var("args"), e_int(3)), e_index(e_var("args"), e_int(4)), e_index(e_var("args"), e_int(5))])),
                        ]),
                    ], None),
                    s_return(e_closure_call("f", vec![e_spread(e_var("args"))])),
                ]),
        )
        .method(
            method("__elephc_target")
                .protected()
                .returns(t_mixed())
                .body(vec![
                    s_return(e_ternary(e_call("isset", vec![e_index(e_this_prop("__f"), e_str("int"))]), e_call("__elephc_refl_run", vec![e_index(e_this_prop("__f"), e_str("n"))]), e_index(e_this_prop("__f"), e_str("n")))),
                ]),
        )
        .method(
            method("getClosure")
                .returns(t_class("Closure"))
                .body(vec![
                    s_return(e_call("__elephc_refl_closure", vec![e_null_coalesce(e_this_prop("__closure"), e_static_call("Closure", "fromCallable", vec![e_method_call(e_this(), "__elephc_target", vec![])]))])),
                ]),
        )
        .build()
}

/// `ReflectionMethod` — transcribed from the PHP form.
fn decl_class_reflectionmethod() -> Stmt {
    class("ReflectionMethod")
        .extends("ReflectionFunctionAbstract")
        .constant("IS_STATIC", e_int(16))
        .constant_type(TypeExpr::Int)
        .constant("IS_PUBLIC", e_int(1))
        .constant_type(TypeExpr::Int)
        .constant("IS_PROTECTED", e_int(2))
        .constant_type(TypeExpr::Int)
        .constant("IS_PRIVATE", e_int(4))
        .constant_type(TypeExpr::Int)
        .constant("IS_ABSTRACT", e_int(64))
        .constant_type(TypeExpr::Int)
        .constant("IS_FINAL", e_int(32))
        .constant_type(TypeExpr::Int)
        .prop("class", TypeExpr::Str, None)
        .protected_prop("__i", TypeExpr::Int, Some(e_int(0)))
        .protected_prop("__s", t_mixed(), Some(e_null()))
        .method(
            method("__construct")
                .param("objectOrMethod", t_mixed())
                .param_attr_with("__ElephcType", vec![e_str("object|string")])
                .param_default("method", t_nullable(TypeExpr::Str), e_null())
                .body(vec![
                    s_if(
                        e_binop(e_binop(e_const("PHP_VERSION_ID"), BinOp::GtEq, e_int(80400)), BinOp::And, e_binop(e_call("func_num_args", vec![]), BinOp::StrictEq, e_int(1))),
                        vec![
                            s_expr(e_call("__elephc_refl_deprecated", vec![e_str("Calling ReflectionMethod::__construct() with 1 argument is deprecated, use ReflectionMethod::createFromMethodName() instead")])),
                        ],
                        vec![],
                        None,
                    ),
                    s_assign("objectOrMethod", e_call("__elephc_refl_arg", vec![e_var("objectOrMethod"), e_str("object|string"), e_str("ReflectionMethod::__construct"), e_int(1), e_str("objectOrMethod")])),
                    s_expr(e_method_call(e_this(), "__elephc_find", vec![e_var("objectOrMethod"), e_var("method"), e_str("__construct(): Argument #1 ($objectOrMethod)")])),
                ]),
        )
        .method(
            method("__elephc_find")
                .param("objectOrMethod", t_mixed())
                .param("method", t_nullable(TypeExpr::Str))
                .param("argument", TypeExpr::Str)
                .returns(TypeExpr::Void)
                .body(vec![
                    s_assign("class", e_str("")),
                    s_if(
                        e_call("is_object", vec![e_var("objectOrMethod")]),
                        vec![
                            s_if(
                                e_binop(e_var("method"), BinOp::StrictEq, e_null()),
                                vec![
                                    s_throw(e_new("ValueError", vec![e_str("ReflectionMethod::__construct(): Argument #2 ($method) cannot be null when argument #1 ($objectOrMethod) is an object")])),
                                ],
                                vec![],
                                None,
                            ),
                            s_assign("class", e_call("get_class", vec![e_var("objectOrMethod")])),
                            s_if(
                                e_binop(e_instance_of(e_var("objectOrMethod"), "Closure"), BinOp::And, e_binop(e_call("strtolower", vec![e_var("method")]), BinOp::StrictEq, e_str("__invoke"))),
                                vec![
                                    s_expr(e_method_call(e_this(), "__elephc_invoker", vec![e_var("objectOrMethod")])),
                                    s_return_void(),
                                ],
                                vec![],
                                None,
                            ),
                        ],
                        vec![
                        (e_binop(e_var("method"), BinOp::StrictEq, e_null()), vec![
                            s_assign("at", e_call("strpos", vec![e_var("objectOrMethod"), e_str("::")])),
                            s_if(
                                e_binop(e_var("at"), BinOp::StrictEq, e_bool(false)),
                                vec![
                                    s_throw(e_new("ReflectionException", vec![e_binop(e_binop(e_str("ReflectionMethod::"), BinOp::Concat, e_var("argument")), BinOp::Concat, e_str(" must be a valid method name"))])),
                                ],
                                vec![],
                                None,
                            ),
                            s_assign("class", e_call("substr", vec![e_var("objectOrMethod"), e_int(0), e_var("at")])),
                            s_assign("method", e_call("substr", vec![e_var("objectOrMethod"), e_binop(e_var("at"), BinOp::Add, e_int(2))])),
                        ]),
                    ],
                        Some(vec![
                        s_assign("class", e_cast(CastType::String, e_var("objectOrMethod"))),
                    ]),
                    ),
                    s_assign("record", e_call("__elephc_refl_need_class", vec![e_var("class"), e_int(0)])),
                    s_assign("entry", e_null_coalesce(e_index(e_call("__elephc_refl_methods", vec![e_var("record")]), e_call("strtolower", vec![e_var("method")])), e_null())),
                    s_if(
                        e_binop(e_var("entry"), BinOp::StrictEq, e_null()),
                        vec![
                            s_throw(e_new("ReflectionException", vec![e_binop(e_binop(e_binop(e_binop(e_str("Method "), BinOp::Concat, e_index(e_var("record"), e_str("n"))), BinOp::Concat, e_str("::")), BinOp::Concat, e_var("method")), BinOp::Concat, e_str("() does not exist"))])),
                        ],
                        vec![],
                        None,
                    ),
                    s_expr(e_method_call(e_this(), "__elephc_bind", vec![e_var("entry")])),
                    s_prop_assign(e_this(), "__s", e_var("record")),
                ]),
        )
        .method(
            method("__elephc_invoker")
                .param("closure", t_mixed())
                .returns(TypeExpr::Void)
                .body(vec![
                    s_prop_assign(e_this(), "__c", e_call("__elephc_refl_class", vec![e_str("Closure")])),
                    s_prop_assign(e_this(), "__s", e_this_prop("__c")),
                    s_prop_assign(e_this(), "__i", e_neg(e_int(1))),
                    s_prop_assign(e_this(), "__closure", e_var("closure")),
                    s_prop_assign(e_this(), "__f", e_call("__elephc_refl_closure_invoke", vec![e_var("closure")])),
                    s_prop_assign(e_this(), "name", e_str("__invoke")),
                    s_prop_assign(e_this(), "class", e_str("Closure")),
                ]),
        )
        .method(
            method("__elephc_bind")
                .param("entry", t_array())
                .returns(TypeExpr::Void)
                .body(vec![
                    s_prop_assign(e_this(), "__c", e_call("__elephc_refl_class", vec![e_index(e_var("entry"), e_int(0))])),
                    s_prop_assign(e_this(), "__s", e_this_prop("__c")),
                    s_prop_assign(e_this(), "__i", e_index(e_var("entry"), e_int(1))),
                    s_prop_assign(e_this(), "__f", e_call("__elephc_refl_method_record", vec![e_this_prop("__c"), e_index(e_var("entry"), e_int(1))])),
                    s_prop_assign(e_this(), "name", e_index(e_this_prop("__f"), e_str("n"))),
                    s_prop_assign(e_this(), "class", e_index(e_this_prop("__c"), e_str("n"))),
                ]),
        )
        .method(
            method("__elephc_abstract")
                .param("class", t_mixed())
                .param("record", t_mixed())
                .returns(TypeExpr::Void)
                .body(vec![
                    s_prop_assign(e_this(), "__c", e_var("class")),
                    s_prop_assign(e_this(), "__s", e_var("class")),
                    s_prop_assign(e_this(), "__i", e_neg(e_int(1))),
                    s_prop_assign(e_this(), "__f", e_var("record")),
                    s_prop_assign(e_this(), "name", e_index(e_var("record"), e_str("n"))),
                    s_prop_assign(e_this(), "class", e_index(e_var("class"), e_str("n"))),
                ]),
        )
        .method(
            method("createFromMethodName")
                .static_()
                .param("method", TypeExpr::Str)
                .returns(t_class("static"))
                .body(vec![
                    s_if(
                        e_binop(e_static_class(), BinOp::StrictEq, e_str("ReflectionMethod")),
                        vec![
                            s_assign("at", e_call("strpos", vec![e_var("method"), e_str("::")])),
                            s_if(
                                e_binop(e_var("at"), BinOp::StrictNotEq, e_bool(false)),
                                vec![
                                    s_return(e_new("ReflectionMethod", vec![e_call("substr", vec![e_var("method"), e_int(0), e_var("at")]), e_call("substr", vec![e_var("method"), e_binop(e_var("at"), BinOp::Add, e_int(2))])])),
                                ],
                                vec![],
                                None,
                            ),
                            s_throw(e_new("ReflectionException", vec![e_str("ReflectionMethod::createFromMethodName(): Argument #1 ($method) must be a valid method name")])),
                        ],
                        vec![],
                        None,
                    ),
                    s_assign("made", e_call("__elephc_refl_instance", vec![e_static_class()])),
                    s_expr(e_method_call(e_var("made"), "__elephc_find", vec![e_var("method"), e_null(), e_str("createFromMethodName(): Argument #1 ($method)")])),
                    s_return(e_var("made")),
                ]),
        )
        .method(
            method("__toString")
                .returns(TypeExpr::Str)
                .body(vec![
                    s_return(e_call("__elephc_refl_function_text", vec![e_this_prop("__f"), e_this_prop("__c"), e_this_prop("__s"), e_str(""), e_null()])),
                ]),
        )
        .method(
            method("isPublic")
                .returns(TypeExpr::Bool)
                .body(vec![
                    s_return(e_binop(e_binop(e_index(e_this_prop("__f"), e_str("flags")), BinOp::BitAnd, e_int(1)), BinOp::StrictNotEq, e_int(0))),
                ]),
        )
        .method(
            method("isPrivate")
                .returns(TypeExpr::Bool)
                .body(vec![
                    s_return(e_binop(e_binop(e_index(e_this_prop("__f"), e_str("flags")), BinOp::BitAnd, e_int(4)), BinOp::StrictNotEq, e_int(0))),
                ]),
        )
        .method(
            method("isProtected")
                .returns(TypeExpr::Bool)
                .body(vec![
                    s_return(e_binop(e_binop(e_index(e_this_prop("__f"), e_str("flags")), BinOp::BitAnd, e_int(2)), BinOp::StrictNotEq, e_int(0))),
                ]),
        )
        .method(
            method("isAbstract")
                .returns(TypeExpr::Bool)
                .body(vec![
                    s_return(e_binop(e_binop(e_index(e_this_prop("__f"), e_str("flags")), BinOp::BitAnd, e_int(64)), BinOp::StrictNotEq, e_int(0))),
                ]),
        )
        .method(
            method("isFinal")
                .returns(TypeExpr::Bool)
                .body(vec![
                    s_return(e_binop(e_binop(e_index(e_this_prop("__f"), e_str("flags")), BinOp::BitAnd, e_int(32)), BinOp::StrictNotEq, e_int(0))),
                ]),
        )
        .method(
            method("isConstructor")
                .returns(TypeExpr::Bool)
                .body(vec![
                    s_return(e_binop(e_binop(e_call("strtolower", vec![e_index(e_this_prop("__f"), e_str("n"))]), BinOp::StrictEq, e_str("__construct")), BinOp::And, e_binop(e_null_coalesce(e_index(e_index(e_call("__elephc_refl_methods", vec![e_this_prop("__s")]), e_str("__construct")), e_int(0)), e_str("")), BinOp::StrictEq, e_index(e_this_prop("__c"), e_str("n"))))),
                ]),
        )
        .method(
            method("isDestructor")
                .returns(TypeExpr::Bool)
                .body(vec![
                    s_return(e_binop(e_call("strtolower", vec![e_index(e_this_prop("__f"), e_str("n"))]), BinOp::StrictEq, e_str("__destruct"))),
                ]),
        )
        .method(
            method("getModifiers")
                .returns(TypeExpr::Int)
                .body(vec![
                    s_return(e_index(e_this_prop("__f"), e_str("flags"))),
                ]),
        )
        .method(
            method("getClosure")
                .param_default("object", t_mixed(), e_null())
                .param_attr_with("__ElephcType", vec![e_str("?object")])
                .returns(t_class("Closure"))
                .body(vec![
                    s_assign("object", e_call("__elephc_refl_arg", vec![e_var("object"), e_str("?object"), e_str("ReflectionMethod::getClosure"), e_int(1), e_str("object")])),
                    s_if(
                        e_binop(e_index(e_this_prop("__f"), e_str("flags")), BinOp::BitAnd, e_int(16)),
                        vec![
                            s_return(e_call("__elephc_refl_closure", vec![e_call("__elephc_refl_x_callable", vec![e_index(e_this_prop("__c"), e_str("id")), e_this_prop("__i"), e_null()])])),
                        ],
                        vec![],
                        None,
                    ),
                    s_if(
                        e_binop(e_var("object"), BinOp::StrictEq, e_null()),
                        vec![
                            s_throw(e_new("ValueError", vec![e_str("ReflectionMethod::getClosure(): Argument #1 ($object) cannot be null for non-static methods")])),
                        ],
                        vec![],
                        None,
                    ),
                    s_if(
                        e_not(e_call("__elephc_refl_is_instance", vec![e_var("object"), e_this_prop("__c")])),
                        vec![
                            s_throw(e_new("ReflectionException", vec![e_str("Given object is not an instance of the class this method was declared in")])),
                        ],
                        vec![],
                        None,
                    ),
                    s_if(
                        e_binop(e_this_prop("__i"), BinOp::Lt, e_int(0)),
                        vec![
                            s_return(e_call("__elephc_refl_closure", vec![e_var("object")])),
                        ],
                        vec![],
                        None,
                    ),
                    s_return(e_call("__elephc_refl_closure", vec![e_call("__elephc_refl_x_callable", vec![e_index(e_this_prop("__c"), e_str("id")), e_this_prop("__i"), e_var("object")])])),
                ]),
        )
        .method(
            method("invoke")
                .param_default("object", t_mixed(), e_null())
                .param_attr_with("__ElephcType", vec![e_str("?object")])
                .variadic("args", Some(t_mixed()))
                .returns(t_mixed())
                .body(vec![
                    s_if(
                        e_binop(e_binop(e_call("func_num_args", vec![]), BinOp::StrictEq, e_int(0)), BinOp::And, e_not(e_binop(e_index(e_this_prop("__f"), e_str("flags")), BinOp::BitAnd, e_int(64)))),
                        vec![
                            s_throw(e_new("ArgumentCountError", vec![e_str("ReflectionMethod::invoke() expects at least 1 argument, 0 given")])),
                        ],
                        vec![],
                        None,
                    ),
                    s_return(e_method_call(e_this(), "__elephc_invoke", vec![e_var("object"), e_var("args"), e_str("invoke")])),
                ]),
        )
        .method(
            method("invokeArgs")
                .param_default("object", t_mixed(), e_null())
                .param_attr_with("__ElephcType", vec![e_str("?object")])
                .param_default("args", t_array(), e_array(vec![]))
                .returns(t_mixed())
                .body(vec![
                    s_if(
                        e_binop(e_binop(e_call("func_num_args", vec![]), BinOp::Lt, e_int(2)), BinOp::And, e_not(e_binop(e_index(e_this_prop("__f"), e_str("flags")), BinOp::BitAnd, e_int(64)))),
                        vec![
                            s_throw(e_new("ArgumentCountError", vec![e_binop(e_binop(e_str("ReflectionMethod::invokeArgs() expects exactly 2 arguments, "), BinOp::Concat, e_call("func_num_args", vec![])), BinOp::Concat, e_str(" given"))])),
                        ],
                        vec![],
                        None,
                    ),
                    s_return(e_method_call(e_this(), "__elephc_invoke", vec![e_var("object"), e_var("args"), e_str("invokeArgs")])),
                ]),
        )
        .method(
            method("__elephc_invoke")
                .protected()
                .param("object", t_mixed())
                .param("args", t_array())
                .param("method", TypeExpr::Str)
                .returns(t_mixed())
                .body(vec![
                    s_assign("flags", e_index(e_this_prop("__f"), e_str("flags"))),
                    s_if(
                        e_binop(e_var("flags"), BinOp::BitAnd, e_int(64)),
                        vec![
                            s_throw(e_new("ReflectionException", vec![e_binop(e_binop(e_binop(e_binop(e_str("Trying to invoke abstract method "), BinOp::Concat, e_index(e_this_prop("__c"), e_str("n"))), BinOp::Concat, e_str("::")), BinOp::Concat, e_index(e_this_prop("__f"), e_str("n"))), BinOp::Concat, e_str("()"))])),
                        ],
                        vec![],
                        None,
                    ),
                    s_assign("object", e_call("__elephc_refl_arg", vec![e_var("object"), e_str("?object"), e_binop(e_str("ReflectionMethod::"), BinOp::Concat, e_var("method")), e_int(1), e_str("object")])),
                    s_if(
                        e_binop(e_var("flags"), BinOp::BitAnd, e_int(16)),
                        vec![
                            s_assign("object", e_null()),
                        ],
                        vec![
                        (e_binop(e_var("object"), BinOp::StrictEq, e_null()), vec![
                            s_throw(e_new("ReflectionException", vec![e_binop(e_binop(e_binop(e_binop(e_str("Trying to invoke non static method "), BinOp::Concat, e_index(e_this_prop("__c"), e_str("n"))), BinOp::Concat, e_str("::")), BinOp::Concat, e_index(e_this_prop("__f"), e_str("n"))), BinOp::Concat, e_str("() without an object"))])),
                        ]),
                        (e_not(e_call("__elephc_refl_is_instance", vec![e_var("object"), e_this_prop("__c")])), vec![
                            s_throw(e_new("ReflectionException", vec![e_str("Given object is not an instance of the class this method was declared in")])),
                        ]),
                    ],
                        None,
                    ),
                    s_assign("args", e_call("__elephc_refl_bind", vec![e_this_prop("__f"), e_binop(e_binop(e_index(e_this_prop("__c"), e_str("n")), BinOp::Concat, e_str("::")), BinOp::Concat, e_index(e_this_prop("__f"), e_str("n"))), e_var("args"), e_int(0)])),
                    s_assign("f", e_null()),
                    s_if(
                        e_binop(e_this_prop("__i"), BinOp::Lt, e_int(0)),
                        vec![
                            s_assign("f", e_var("object")),
                        ],
                        vec![
                        (e_binop(e_binop(e_var("flags"), BinOp::BitAnd, e_int(16)), BinOp::And, e_binop(e_index(e_this_prop("__s"), e_str("id")), BinOp::StrictNotEq, e_index(e_this_prop("__c"), e_str("id")))), vec![
                            s_assign("f", e_call("__elephc_refl_x_callable", vec![e_index(e_this_prop("__c"), e_str("id")), e_binop(e_binop(e_binop(e_index(e_this_prop("__s"), e_str("id")), BinOp::Add, e_int(1)), BinOp::ShiftLeft, e_int(16)), BinOp::BitOr, e_this_prop("__i")), e_null()])),
                        ]),
                    ],
                        None,
                    ),
                    s_assign("f", e_null_coalesce(e_var("f"), e_call("__elephc_refl_x_callable", vec![e_index(e_this_prop("__c"), e_str("id")), e_this_prop("__i"), e_var("object")]))),
                    s_return(e_closure_call("f", vec![e_spread(e_var("args"))])),
                ]),
        )
        .method(
            method("getDeclaringClass")
                .returns(t_class("ReflectionClass"))
                .body(vec![
                    s_return(e_call("__elephc_refl_make_class", vec![e_index(e_this_prop("__c"), e_str("n"))])),
                ]),
        )
        .method(
            method("getPrototype")
                .returns(t_class("ReflectionMethod"))
                .body(vec![
                    s_assign("entry", e_method_call(e_this(), "__elephc_prototype", vec![])),
                    s_if(
                        e_binop(e_var("entry"), BinOp::StrictEq, e_null()),
                        vec![
                            s_throw(e_new("ReflectionException", vec![e_binop(e_binop(e_binop(e_binop(e_str("Method "), BinOp::Concat, e_index(e_this_prop("__s"), e_str("n"))), BinOp::Concat, e_str("::")), BinOp::Concat, e_index(e_this_prop("__f"), e_str("n"))), BinOp::Concat, e_str(" does not have a prototype"))])),
                        ],
                        vec![],
                        None,
                    ),
                    s_return(e_new("ReflectionMethod", vec![e_index(e_var("entry"), e_int(0)), e_index(e_this_prop("__f"), e_str("n"))])),
                ]),
        )
        .method(
            method("hasPrototype")
                .returns(TypeExpr::Bool)
                .body(vec![
                    s_return(e_binop(e_method_call(e_this(), "__elephc_prototype", vec![]), BinOp::StrictNotEq, e_null())),
                ]),
        )
        .method(
            method("__elephc_prototype")
                .protected()
                .returns(t_mixed())
                .body(vec![
                    s_return(e_ternary(e_binop(e_binop(e_this_prop("__i"), BinOp::Lt, e_int(0)), BinOp::Or, e_call("isset", vec![e_index(e_this_prop("__f"), e_str("hook"))])), e_null(), e_call("__elephc_refl_prototype", vec![e_this_prop("__s"), e_call("strtolower", vec![e_index(e_this_prop("__f"), e_str("n"))])]))),
                ]),
        )
        .method(
            method("setAccessible")
                .attributed(attr("\\Deprecated", vec![e_named_arg("since", e_str("8.5")), e_named_arg("message", e_str("as it has no effect since PHP 8.1"))]))
                .param("accessible", TypeExpr::Bool)
                .keep_unread_params()
                .returns(TypeExpr::Void)
                .body(vec![
                    s_if(
                        e_binop(e_const("PHP_VERSION_ID"), BinOp::GtEq, e_int(80500)),
                        vec![
                            s_expr(e_call("__elephc_builtin_deprecated", vec![e_str("Method ReflectionMethod::setAccessible() is deprecated since 8.5, as it has no effect since PHP 8.1")])),
                        ],
                        vec![],
                        None,
                    ),
                ]),
        )
        .build()
}

/// `__elephc_refl_parameter_owner` — transcribed from the PHP form.
fn decl_fn_elephc_refl_parameter_owner() -> Stmt {
    function("__elephc_refl_parameter_owner")
        .param("function", t_mixed())
        .returns(t_class("ReflectionFunctionAbstract"))
        .body(vec![
            s_if(
                e_binop(e_call("is_string", vec![e_var("function")]), BinOp::Or, e_instance_of(e_var("function"), "Closure")),
                vec![
                    s_return(e_new("ReflectionFunction", vec![e_var("function")])),
                ],
                vec![],
                None,
            ),
            s_if(
                e_call("is_array", vec![e_var("function")]),
                vec![
                    s_if(
                        e_binop(e_not(e_call("isset", vec![e_index(e_var("function"), e_int(0))])), BinOp::Or, e_not(e_call("isset", vec![e_index(e_var("function"), e_int(1))]))),
                        vec![
                            s_throw(e_new("ReflectionException", vec![e_str("Expected array($object, $method) or array($classname, $method)")])),
                        ],
                        vec![],
                        None,
                    ),
                    s_return(e_new("ReflectionMethod", vec![e_ternary(e_call("is_object", vec![e_index(e_var("function"), e_int(0))]), e_index(e_var("function"), e_int(0)), e_cast(CastType::String, e_index(e_var("function"), e_int(0)))), e_cast(CastType::String, e_index(e_var("function"), e_int(1)))])),
                ],
                vec![],
                None,
            ),
            s_if(
                e_call("is_object", vec![e_var("function")]),
                vec![
                    s_assign("name", e_call("get_class", vec![e_var("function")])),
                    s_if(
                        e_not(e_call("isset", vec![e_index(e_call("__elephc_refl_methods", vec![e_call("__elephc_refl_class", vec![e_var("name")])]), e_str("__invoke"))])),
                        vec![
                            s_throw(e_new("ReflectionException", vec![e_binop(e_binop(e_str("Method "), BinOp::Concat, e_var("name")), BinOp::Concat, e_str("::__invoke() does not exist"))])),
                        ],
                        vec![],
                        None,
                    ),
                    s_return(e_new("ReflectionMethod", vec![e_var("function"), e_str("__invoke")])),
                ],
                vec![],
                None,
            ),
            s_throw(e_new("ReflectionException", vec![e_binop(e_binop(e_str("ReflectionParameter::__construct(): Argument #1 ($function) must be a string, an array(class, method), or a callable object, "), BinOp::Concat, e_call("get_debug_type", vec![e_var("function")])), BinOp::Concat, e_str(" given"))])),
        ])
        .build()
}

/// `ReflectionParameter` — transcribed from the PHP form.
fn decl_class_reflectionparameter() -> Stmt {
    class("ReflectionParameter")
        .implements("Stringable")
        .implements("Reflector")
        .prop("name", TypeExpr::Str, None)
        .protected_prop("__fn", t_mixed(), Some(e_null()))
        .protected_prop("__f", t_mixed(), None)
        .protected_prop("__c", t_mixed(), Some(e_null()))
        .protected_prop("__p", t_mixed(), None)
        .protected_prop("__i", TypeExpr::Int, Some(e_int(0)))
        .method(
            method("__clone")
                .private()
                .returns(TypeExpr::Void),
        )
        .method(
            method("__elephc_make")
                .static_()
                .param("fn", t_class("ReflectionFunctionAbstract"))
                .param("f", t_mixed())
                .param("c", t_mixed())
                .param("i", TypeExpr::Int)
                .returns(t_class("ReflectionParameter"))
                .body(vec![
                    s_assign("p", e_call("__elephc_refl_op_alloc", vec![e_str("ReflectionParameter")])),
                    s_expr(e_method_call(e_var("p"), "__elephc_bind", vec![e_var("fn"), e_var("f"), e_var("c"), e_var("i")])),
                    s_return(e_var("p")),
                ]),
        )
        .method(
            method("__elephc_bind")
                .param("fn", t_mixed())
                .param("f", t_mixed())
                .param("c", t_mixed())
                .param("i", TypeExpr::Int)
                .returns(TypeExpr::Void)
                .body(vec![
                    s_prop_assign(e_this(), "__fn", e_var("fn")),
                    s_prop_assign(e_this(), "__f", e_var("f")),
                    s_prop_assign(e_this(), "__c", e_var("c")),
                    s_prop_assign(e_this(), "__i", e_var("i")),
                    s_prop_assign(e_this(), "__p", e_index(e_index(e_var("f"), e_str("p")), e_var("i"))),
                    s_prop_assign(e_this(), "name", e_index(e_this_prop("__p"), e_str("n"))),
                ]),
        )
        .method(
            method("__construct")
                .param_untyped("function")
                .param("param", t_union(vec![TypeExpr::Int, TypeExpr::Str]))
                .body(vec![
                    s_assign("fn", e_call("__elephc_refl_parameter_owner", vec![e_var("function")])),
                    s_assign("f", e_method_call(e_var("fn"), "__elephc_record", vec![])),
                    s_assign("params", e_null_coalesce(e_index(e_var("f"), e_str("p")), e_array(vec![]))),
                    s_assign("at", e_neg(e_int(1))),
                    s_if(
                        e_call("is_int", vec![e_var("param")]),
                        vec![
                            s_if(
                                e_binop(e_var("param"), BinOp::Lt, e_int(0)),
                                vec![
                                    s_throw(e_new("ValueError", vec![e_str("ReflectionParameter::__construct(): Argument #2 ($param) must be greater than or equal to 0")])),
                                ],
                                vec![],
                                None,
                            ),
                            s_if(
                                e_binop(e_var("param"), BinOp::GtEq, e_call("count", vec![e_var("params")])),
                                vec![
                                    s_throw(e_new("ReflectionException", vec![e_str("The parameter specified by its offset could not be found")])),
                                ],
                                vec![],
                                None,
                            ),
                            s_assign("at", e_var("param")),
                        ],
                        vec![],
                        Some(vec![
                        s_foreach(e_var("params"), Some("i"), "p", vec![
                            s_if(
                                e_binop(e_index(e_var("p"), e_str("n")), BinOp::StrictEq, e_var("param")),
                                vec![
                                    s_assign("at", e_var("i")),
                                    s_break(1),
                                ],
                                vec![],
                                None,
                            ),
                        ]),
                        s_if(
                            e_binop(e_var("at"), BinOp::Lt, e_int(0)),
                            vec![
                                s_throw(e_new("ReflectionException", vec![e_str("The parameter specified by its name could not be found")])),
                            ],
                            vec![],
                            None,
                        ),
                    ]),
                    ),
                    s_expr(e_method_call(e_this(), "__elephc_bind", vec![e_var("function"), e_var("f"), e_method_call(e_var("fn"), "__elephc_scope", vec![]), e_var("at")])),
                ]),
        )
        .method(
            method("__toString")
                .returns(TypeExpr::Str)
                .body(vec![
                    s_return(e_call("__elephc_refl_parameter_text", vec![e_this_prop("__f"), e_this_prop("__p"), e_this_prop("__i")])),
                ]),
        )
        .method(
            method("getName")
                .returns(TypeExpr::Str)
                .body(vec![
                    s_return(e_index(e_this_prop("__p"), e_str("n"))),
                ]),
        )
        .method(
            method("isPassedByReference")
                .returns(TypeExpr::Bool)
                .body(vec![
                    s_return(e_call("isset", vec![e_index(e_this_prop("__p"), e_str("ref"))])),
                ]),
        )
        .method(
            method("canBePassedByValue")
                .returns(TypeExpr::Bool)
                .body(vec![
                    s_return(e_binop(e_not(e_call("isset", vec![e_index(e_this_prop("__p"), e_str("ref"))])), BinOp::Or, e_call("isset", vec![e_index(e_this_prop("__p"), e_str("prefer"))]))),
                ]),
        )
        .method(
            method("__elephc_scope")
                .protected()
                .returns(t_mixed())
                .body(vec![
                    s_return(e_null_coalesce(e_this_prop("__c"), e_ternary(e_call("isset", vec![e_index(e_this_prop("__f"), e_str("scope"))]), e_call("__elephc_refl_class", vec![e_index(e_this_prop("__f"), e_str("scope"))]), e_null()))),
                ]),
        )
        .method(
            method("getDeclaringFunction")
                .returns(t_class("ReflectionFunctionAbstract"))
                .body(vec![
                    s_if(
                        e_binop(e_binop(e_this_prop("__c"), BinOp::StrictEq, e_null()), BinOp::And, e_call("isset", vec![e_index(e_this_prop("__f"), e_str("scope"))])),
                        vec![
                            s_assign("made", e_call("__elephc_refl_op_alloc", vec![e_str("ReflectionMethod")])),
                            s_expr(e_method_call(e_var("made"), "__elephc_abstract", vec![e_method_call(e_this(), "__elephc_scope", vec![]), e_this_prop("__f")])),
                            s_return(e_var("made")),
                        ],
                        vec![],
                        None,
                    ),
                    s_return(e_ternary(e_instance_of(e_this_prop("__fn"), "ReflectionFunctionAbstract"), e_this_prop("__fn"), e_call("__elephc_refl_parameter_owner", vec![e_this_prop("__fn")]))),
                ]),
        )
        .method(
            method("getDeclaringClass")
                .returns(t_nullable(t_class("ReflectionClass")))
                .body(vec![
                    s_assign("class", e_method_call(e_this(), "__elephc_scope", vec![])),
                    s_return(e_ternary(e_binop(e_var("class"), BinOp::StrictEq, e_null()), e_null(), e_call("__elephc_refl_make_class", vec![e_index(e_var("class"), e_str("n"))]))),
                ]),
        )
        .method(
            method("getClass")
                .attributed(attr("\\Deprecated", vec![e_named_arg("since", e_str("8.0")), e_named_arg("message", e_str("use ReflectionParameter::getType() instead"))]))
                .returns(t_nullable(t_class("ReflectionClass")))
                .body(vec![
                    s_expr(e_call("__elephc_builtin_deprecated", vec![e_str("Method ReflectionParameter::getClass() is deprecated since 8.0, use ReflectionParameter::getType() instead")])),
                    s_assign("type", e_null_coalesce(e_index(e_this_prop("__p"), e_str("t")), e_null())),
                    s_if(
                        e_binop(e_binop(e_var("type"), BinOp::StrictEq, e_null()), BinOp::Or, e_binop(e_binop(e_call("strpos", vec![e_var("type"), e_str("&")]), BinOp::StrictNotEq, e_bool(false)), BinOp::And, e_binop(e_call("strpos", vec![e_var("type"), e_str("|")]), BinOp::StrictEq, e_bool(false)))),
                        vec![
                            s_return(e_null()),
                        ],
                        vec![],
                        None,
                    ),
                    s_foreach(e_call("__elephc_refl_type_members", vec![e_var("type")]), None, "name", vec![
                        s_if(
                            e_binop(e_index(e_var("name"), e_int(0)), BinOp::StrictEq, e_str("?")),
                            vec![
                                s_assign("name", e_call("substr", vec![e_var("name"), e_int(1)])),
                            ],
                            vec![],
                            None,
                        ),
                        s_if(
                            e_binop(e_binop(e_binop(e_var("name"), BinOp::StrictEq, e_str("self")), BinOp::Or, e_binop(e_var("name"), BinOp::StrictEq, e_str("parent"))), BinOp::Or, e_binop(e_var("name"), BinOp::StrictEq, e_str("static"))),
                            vec![
                                s_assign("class", e_method_call(e_this(), "__elephc_scope", vec![])),
                                s_if(
                                    e_binop(e_var("class"), BinOp::StrictEq, e_null()),
                                    vec![
                                        s_throw(e_new("ReflectionException", vec![e_binop(e_binop(e_str("Parameter uses \""), BinOp::Concat, e_var("name")), BinOp::Concat, e_str("\" as type but function is not a class member"))])),
                                    ],
                                    vec![],
                                    None,
                                ),
                                s_if(
                                    e_binop(e_var("name"), BinOp::StrictEq, e_str("parent")),
                                    vec![
                                        s_if(
                                            e_not(e_call("isset", vec![e_index(e_var("class"), e_str("parent"))])),
                                            vec![
                                                s_throw(e_new("ReflectionException", vec![e_str("Parameter uses \"parent\" as type although class does not have a parent")])),
                                            ],
                                            vec![],
                                            None,
                                        ),
                                        s_return(e_call("__elephc_refl_make_class", vec![e_index(e_var("class"), e_str("parent"))])),
                                    ],
                                    vec![],
                                    None,
                                ),
                                s_return(e_call("__elephc_refl_make_class", vec![e_index(e_var("class"), e_str("n"))])),
                            ],
                            vec![],
                            None,
                        ),
                        s_if(
                            e_call("in_array", vec![e_var("name"), e_array(vec![e_str("int"), e_str("float"), e_str("string"), e_str("bool"), e_str("false"), e_str("true"), e_str("array"), e_str("iterable"), e_str("callable"), e_str("object"), e_str("mixed"), e_str("void"), e_str("never"), e_str("null")]), e_bool(true)]),
                            vec![
                                s_continue(1),
                            ],
                            vec![],
                            None,
                        ),
                        s_return(e_call("__elephc_refl_make_class", vec![e_var("name")])),
                    ]),
                    s_return(e_null()),
                ]),
        )
        .method(
            method("hasType")
                .returns(TypeExpr::Bool)
                .body(vec![
                    s_return(e_call("isset", vec![e_index(e_this_prop("__p"), e_str("t"))])),
                ]),
        )
        .method(
            method("getType")
                .returns(t_nullable(t_class("ReflectionType")))
                .body(vec![
                    s_return(e_call("__elephc_refl_type", vec![e_null_coalesce(e_index(e_this_prop("__p"), e_str("t")), e_null())])),
                ]),
        )
        .method(
            method("isArray")
                .attributed(attr("\\Deprecated", vec![e_named_arg("since", e_str("8.0")), e_named_arg("message", e_str("use ReflectionParameter::getType() instead"))]))
                .returns(TypeExpr::Bool)
                .body(vec![
                    s_expr(e_call("__elephc_builtin_deprecated", vec![e_str("Method ReflectionParameter::isArray() is deprecated since 8.0, use ReflectionParameter::getType() instead")])),
                    s_return(e_call("in_array", vec![e_null_coalesce(e_index(e_this_prop("__p"), e_str("t")), e_str("")), e_array(vec![e_str("array"), e_str("?array")]), e_bool(true)])),
                ]),
        )
        .method(
            method("isCallable")
                .attributed(attr("\\Deprecated", vec![e_named_arg("since", e_str("8.0")), e_named_arg("message", e_str("use ReflectionParameter::getType() instead"))]))
                .returns(TypeExpr::Bool)
                .body(vec![
                    s_expr(e_call("__elephc_builtin_deprecated", vec![e_str("Method ReflectionParameter::isCallable() is deprecated since 8.0, use ReflectionParameter::getType() instead")])),
                    s_return(e_call("in_array", vec![e_null_coalesce(e_index(e_this_prop("__p"), e_str("t")), e_str("")), e_array(vec![e_str("callable"), e_str("?callable")]), e_bool(true)])),
                ]),
        )
        .method(
            method("allowsNull")
                .returns(TypeExpr::Bool)
                .body(vec![
                    s_assign("type", e_method_call(e_this(), "getType", vec![])),
                    s_return(e_binop(e_binop(e_var("type"), BinOp::StrictEq, e_null()), BinOp::Or, e_method_call(e_var("type"), "allowsNull", vec![]))),
                ]),
        )
        .method(
            method("getPosition")
                .returns(TypeExpr::Int)
                .body(vec![
                    s_return(e_this_prop("__i")),
                ]),
        )
        .method(
            method("isOptional")
                .returns(TypeExpr::Bool)
                .body(vec![
                    s_return(e_binop(e_this_prop("__i"), BinOp::GtEq, e_index(e_this_prop("__f"), e_str("req")))),
                ]),
        )
        .method(
            method("isDefaultValueAvailable")
                .returns(TypeExpr::Bool)
                .body(vec![
                    s_return(e_call("isset", vec![e_index(e_this_prop("__p"), e_str("dv"))])),
                ]),
        )
        .method(
            method("__elephc_default")
                .protected()
                .returns(TypeExpr::Int)
                .body(vec![
                    s_if(
                        e_not(e_call("isset", vec![e_index(e_this_prop("__p"), e_str("dv"))])),
                        vec![
                            s_throw(e_new("ReflectionException", vec![e_str("Internal error: Failed to retrieve the default value")])),
                        ],
                        vec![],
                        None,
                    ),
                    s_return(e_index(e_this_prop("__p"), e_str("dv"))),
                ]),
        )
        .method(
            method("getDefaultValue")
                .returns(t_mixed())
                .body(vec![
                    s_return(e_call("__elephc_refl_x_value", vec![e_method_call(e_this(), "__elephc_default", vec![])])),
                ]),
        )
        .method(
            method("isDefaultValueConstant")
                .returns(TypeExpr::Bool)
                .body(vec![
                    s_expr(e_method_call(e_this(), "__elephc_default", vec![])),
                    s_return(e_call("isset", vec![e_index(e_this_prop("__p"), e_str("dc"))])),
                ]),
        )
        .method(
            method("getDefaultValueConstantName")
                .returns(t_nullable(TypeExpr::Str))
                .body(vec![
                    s_expr(e_method_call(e_this(), "__elephc_default", vec![])),
                    s_return(e_null_coalesce(e_index(e_this_prop("__p"), e_str("dc")), e_null())),
                ]),
        )
        .method(
            method("isVariadic")
                .returns(TypeExpr::Bool)
                .body(vec![
                    s_return(e_call("isset", vec![e_index(e_this_prop("__p"), e_str("var"))])),
                ]),
        )
        .method(
            method("isPromoted")
                .returns(TypeExpr::Bool)
                .body(vec![
                    s_return(e_call("isset", vec![e_index(e_this_prop("__p"), e_str("promoted"))])),
                ]),
        )
        .method(
            method("getAttributes")
                .param_default("name", t_nullable(TypeExpr::Str), e_null())
                .param_default("flags", TypeExpr::Int, e_int(0))
                .returns(t_array())
                .body(vec![
                    s_return(e_call("__elephc_refl_attributes", vec![e_null_coalesce(e_index(e_this_prop("__p"), e_str("attr")), e_null()), e_int(32), e_var("name"), e_var("flags")])),
                ]),
        )
        .build()
}

/// `__elephc_refl_op_closure` — transcribed from the PHP form.
fn decl_fn_elephc_refl_op_closure() -> Stmt {
    function("__elephc_refl_op_closure")
        .param("closure", t_mixed())
        .param("part", TypeExpr::Int)
        .keep_unread_params()
        .returns(t_mixed())
        .body(vec![
            s_return(e_null()),
        ])
        .build()
}

/// `__elephc_refl_closure_part` — transcribed from the PHP form.
fn decl_fn_elephc_refl_closure_part() -> Stmt {
    function("__elephc_refl_closure_part")
        .param("closure", t_mixed())
        .param("part", TypeExpr::Int)
        .returns(t_mixed())
        .body(vec![
            s_return(e_call("__elephc_refl_op_closure", vec![e_var("closure"), e_var("part")])),
        ])
        .build()
}

/// `__elephc_refl_closure_target` — transcribed from the PHP form.
fn decl_fn_elephc_refl_closure_target() -> Stmt {
    function("__elephc_refl_closure_target")
        .param("closure", t_mixed())
        .returns(t_array())
        .body(vec![
            s_assign("kind", e_call("__elephc_refl_closure_part", vec![e_var("closure"), e_neg(e_int(1))])),
            s_if(
                e_binop(e_var("kind"), BinOp::StrictEq, e_int(1)),
                vec![
                    s_assign("f", e_call("__elephc_refl_closure_record", vec![e_var("closure")])),
                    s_if(
                        e_call("isset", vec![e_index(e_var("f"), e_str("mg"))]),
                        vec![
                            s_return(e_call("__elephc_refl_magic_target", vec![e_var("f"), e_call("__elephc_refl_closure_captures", vec![e_var("closure")])])),
                        ],
                        vec![],
                        None,
                    ),
                    s_if(
                        e_not(e_call("isset", vec![e_index(e_var("f"), e_str("via"))])),
                        vec![
                            s_return(e_array(vec![e_var("f"), e_null()])),
                        ],
                        vec![],
                        None,
                    ),
                    s_assign("target", e_call("__elephc_refl_method_target", vec![e_call("__elephc_refl_closure_this", vec![e_var("closure")]), e_index(e_index(e_var("f"), e_str("via")), e_int(0)), e_index(e_index(e_var("f"), e_str("via")), e_int(1))])),
                    s_return(e_ternary(e_binop(e_var("target"), BinOp::StrictEq, e_null()), e_array(vec![e_var("f"), e_null()]), e_var("target"))),
                ],
                vec![],
                None,
            ),
            s_assign("name", e_cast(CastType::String, e_call("__elephc_refl_closure_part", vec![e_var("closure"), e_neg(e_int(2))]))),
            s_assign("method", e_call("__elephc_refl_closure_part", vec![e_var("closure"), e_neg(e_int(4))])),
            s_assign("scope", e_cast(CastType::String, e_call("__elephc_refl_closure_part", vec![e_var("closure"), e_neg(e_int(3))]))),
            s_assign("colon", e_call("strpos", vec![e_var("name"), e_str("::")])),
            s_if(
                e_binop(e_binop(e_var("method"), BinOp::StrictEq, e_null()), BinOp::And, e_binop(e_var("colon"), BinOp::StrictNotEq, e_bool(false))),
                vec![
                    s_assign("scope", e_call("substr", vec![e_var("name"), e_int(0), e_var("colon")])),
                    s_assign("method", e_call("substr", vec![e_var("name"), e_binop(e_var("colon"), BinOp::Add, e_int(2))])),
                ],
                vec![],
                None,
            ),
            s_if(
                e_binop(e_var("method"), BinOp::StrictNotEq, e_null()),
                vec![
                    s_assign("target", e_call("__elephc_refl_method_target", vec![e_call("__elephc_refl_closure_this", vec![e_var("closure")]), e_var("scope"), e_var("method")])),
                    s_if(
                        e_binop(e_var("target"), BinOp::StrictNotEq, e_null()),
                        vec![
                            s_return(e_var("target")),
                        ],
                        vec![],
                        None,
                    ),
                ],
                vec![],
                None,
            ),
            s_return(e_array(vec![e_null_coalesce(e_call("__elephc_refl_record", vec![e_binop(e_call("strtolower", vec![e_var("name")]), BinOp::Concat, e_str("()"))]), e_array_assoc(vec![(e_str("n"), e_var("name")), (e_str("req"), e_int(0)), (e_str("int"), e_bool(true))])), e_null()])),
        ])
        .build()
}

/// `__elephc_refl_closure_record` — transcribed from the PHP form.
fn decl_fn_elephc_refl_closure_record() -> Stmt {
    function("__elephc_refl_closure_record")
        .param("closure", t_mixed())
        .returns(t_mixed())
        .body(vec![
            s_return(e_call("__elephc_refl_record", vec![e_binop(e_str("closure:"), BinOp::Concat, e_call("__elephc_refl_closure_part", vec![e_var("closure"), e_neg(e_int(5))]))])),
        ])
        .build()
}

/// `__elephc_refl_method_target` — transcribed from the PHP form.
fn decl_fn_elephc_refl_method_target() -> Stmt {
    function("__elephc_refl_method_target")
        .param("this_", t_mixed())
        .param("scope", TypeExpr::Str)
        .param("method", TypeExpr::Str)
        .returns(t_nullable(t_array()))
        .body(vec![
            s_assign("class", e_call("__elephc_refl_class", vec![e_ternary(e_binop(e_var("this_"), BinOp::StrictNotEq, e_null()), e_call("get_class", vec![e_var("this_")]), e_var("scope"))])),
            s_assign("entry", e_ternary(e_binop(e_var("class"), BinOp::StrictEq, e_null()), e_null(), e_null_coalesce(e_index(e_call("__elephc_refl_methods", vec![e_var("class")]), e_call("strtolower", vec![e_var("method")])), e_null()))),
            s_if(
                e_binop(e_var("entry"), BinOp::StrictEq, e_null()),
                vec![
                    s_return(e_null()),
                ],
                vec![],
                None,
            ),
            s_assign("owner", e_call("__elephc_refl_class", vec![e_index(e_var("entry"), e_int(0))])),
            s_return(e_array(vec![e_call("__elephc_refl_method_record", vec![e_var("owner"), e_index(e_var("entry"), e_int(1))]), e_var("owner")])),
        ])
        .build()
}

/// `__elephc_refl_magic_target` — transcribed from the PHP form.
fn decl_fn_elephc_refl_magic_target() -> Stmt {
    function("__elephc_refl_magic_target")
        .param("wrapper", t_mixed())
        .param("captures", t_array())
        .returns(t_array())
        .body(vec![
            s_assign("object", e_ternary(e_call("is_object", vec![e_index(e_var("captures"), e_str("target"))]), e_index(e_var("captures"), e_str("target")), e_null())),
            s_assign("target", e_call("__elephc_refl_method_target", vec![e_var("object"), e_ternary(e_binop(e_var("object"), BinOp::StrictEq, e_null()), e_index(e_var("captures"), e_str("target")), e_str("")), e_ternary(e_binop(e_var("object"), BinOp::StrictEq, e_null()), e_str("__callStatic"), e_str("__call"))])),
            s_assign("magic", e_index(e_var("target"), e_int(0))),
            s_assign("f", e_array_assoc(vec![(e_str("n"), e_index(e_var("captures"), e_str("method"))), (e_str("int"), e_bool(true)), (e_str("flags"), e_index(e_var("magic"), e_str("flags"))), (e_str("req"), e_int(0)), (e_str("p"), e_array(vec![]))])),
            s_foreach(e_array(vec![e_str("attr"), e_str("depr")]), None, "key", vec![
                s_if(
                    e_call("isset", vec![e_index(e_var("magic"), e_var("key"))]),
                    vec![
                        s_array_assign("f", e_var("key"), e_index(e_var("magic"), e_var("key"))),
                    ],
                    vec![],
                    None,
                ),
            ]),
            s_if(
                e_index(e_var("captures"), e_str("open")),
                vec![
                    s_array_assign("f", e_str("p"), e_index(e_var("wrapper"), e_str("p"))),
                    s_array_assign("f", e_str("var"), e_bool(true)),
                ],
                vec![],
                Some(vec![
                s_array_assign("f", e_str("bare"), e_bool(true)),
            ]),
            ),
            s_return(e_array(vec![e_var("f"), e_index(e_var("target"), e_int(1))])),
        ])
        .build()
}

/// `__elephc_refl_closure_captures` — transcribed from the PHP form.
fn decl_fn_elephc_refl_closure_captures() -> Stmt {
    function("__elephc_refl_closure_captures")
        .param("closure", t_mixed())
        .returns(t_array())
        .body(vec![
            s_assign("out", e_array(vec![])),
            s_assign("count", e_call("__elephc_refl_closure_part", vec![e_var("closure"), e_neg(e_int(6))])),
            s_for(Some(s_assign("i", e_int(0))), Some(e_binop(e_var("i"), BinOp::Lt, e_var("count"))), Some(s_expr(e_post_inc("i"))), vec![
                s_assign("name", e_cast(CastType::String, e_call("__elephc_refl_closure_part", vec![e_var("closure"), e_binop(e_int(2), BinOp::Mul, e_var("i"))]))),
                s_array_assign("out", e_var("name"), e_call("__elephc_refl_closure_part", vec![e_var("closure"), e_binop(e_binop(e_int(2), BinOp::Mul, e_var("i")), BinOp::Add, e_int(1))])),
            ]),
            s_return(e_var("out")),
        ])
        .build()
}

/// `__elephc_refl_closure_this` — transcribed from the PHP form.
fn decl_fn_elephc_refl_closure_this() -> Stmt {
    function("__elephc_refl_closure_this")
        .param("closure", t_mixed())
        .returns(t_mixed())
        .body(vec![
            s_assign("captures", e_call("__elephc_refl_closure_captures", vec![e_var("closure")])),
            s_if(
                e_binop(e_call("__elephc_refl_closure_part", vec![e_var("closure"), e_neg(e_int(1))]), BinOp::StrictEq, e_int(1)),
                vec![
                    s_assign("f", e_call("__elephc_refl_closure_record", vec![e_var("closure")])),
                    s_if(
                        e_call("isset", vec![e_index(e_var("f"), e_str("mg"))]),
                        vec![
                            s_return(e_ternary(e_call("is_object", vec![e_index(e_var("captures"), e_str("target"))]), e_index(e_var("captures"), e_str("target")), e_null())),
                        ],
                        vec![],
                        None,
                    ),
                    s_if(
                        e_not(e_call("isset", vec![e_index(e_var("f"), e_str("via"))])),
                        vec![
                            s_return(e_null_coalesce(e_index(e_var("captures"), e_str("this")), e_null())),
                        ],
                        vec![],
                        None,
                    ),
                ],
                vec![],
                None,
            ),
            s_foreach(e_var("captures"), None, "value", vec![
                s_return(e_ternary(e_call("is_object", vec![e_var("value")]), e_var("value"), e_null())),
            ]),
            s_return(e_null()),
        ])
        .build()
}

/// `__elephc_refl_method_record` — transcribed from the PHP form.
fn decl_fn_elephc_refl_method_record() -> Stmt {
    function("__elephc_refl_method_record")
        .param("class", t_mixed())
        .param("index", TypeExpr::Int)
        .returns(t_mixed())
        .body(vec![
            s_assign("f", e_index(e_index(e_var("class"), e_str("m")), e_var("index"))),
            s_if(
                e_call("isset", vec![e_index(e_var("class"), e_str("int"))]),
                vec![
                    s_array_assign("f", e_str("int"), e_bool(true)),
                    s_if(
                        e_call("isset", vec![e_index(e_var("class"), e_str("ext"))]),
                        vec![
                            s_array_assign("f", e_str("ext"), e_index(e_var("class"), e_str("ext"))),
                        ],
                        vec![],
                        None,
                    ),
                ],
                vec![],
                None,
            ),
            s_return(e_var("f")),
        ])
        .build()
}

/// `__elephc_refl_closure_invoke` — transcribed from the PHP form.
fn decl_fn_elephc_refl_closure_invoke() -> Stmt {
    function("__elephc_refl_closure_invoke")
        .param("closure", t_mixed())
        .returns(t_mixed())
        .body(vec![
            s_assign("f", e_ternary(e_binop(e_var("closure"), BinOp::StrictEq, e_null()), e_array_assoc(vec![(e_str("req"), e_int(0))]), e_index(e_call("__elephc_refl_closure_target", vec![e_var("closure")]), e_int(0)))),
            s_array_assign("f", e_str("n"), e_str("__invoke")),
            s_array_assign("f", e_str("inv"), e_bool(true)),
            s_array_assign("f", e_str("flags"), e_int(1)),
            s_array_assign("f", e_str("int"), e_bool(true)),
            s_assign("params", e_array(vec![])),
            s_foreach(e_null_coalesce(e_index(e_var("f"), e_str("p")), e_array(vec![])), None, "p", vec![
                s_expr(e_call("unset", vec![e_index(e_var("p"), e_str("dv")), e_index(e_var("p"), e_str("dc")), e_index(e_var("p"), e_str("dt"))])),
                s_array_push("params", e_var("p")),
            ]),
            s_array_assign("f", e_str("p"), e_var("params")),
            s_return(e_var("f")),
        ])
        .build()
}

/// `__elephc_refl_arg` — transcribed from the PHP form.
fn decl_fn_elephc_refl_arg() -> Stmt {
    function("__elephc_refl_arg")
        .param("value", t_mixed())
        .param("type", TypeExpr::Str)
        .param("where", TypeExpr::Str)
        .param("at", TypeExpr::Int)
        .param("param", TypeExpr::Str)
        .returns(t_mixed())
        .body(vec![
            s_if(
                e_binop(e_call("is_object", vec![e_var("value")]), BinOp::Or, e_binop(e_binop(e_var("value"), BinOp::StrictEq, e_null()), BinOp::And, e_binop(e_index(e_var("type"), e_int(0)), BinOp::StrictEq, e_str("?")))),
                vec![
                    s_return(e_var("value")),
                ],
                vec![],
                None,
            ),
            s_if(
                e_binop(e_call("strpos", vec![e_var("type"), e_str("string")]), BinOp::StrictNotEq, e_bool(false)),
                vec![
                    s_if(
                        e_call("is_string", vec![e_var("value")]),
                        vec![
                            s_return(e_var("value")),
                        ],
                        vec![],
                        None,
                    ),
                    s_assign("strict", e_call("__elephc_call_strict_types", vec![])),
                    s_if(
                        e_binop(e_not(e_var("strict")), BinOp::And, e_call("is_scalar", vec![e_var("value")])),
                        vec![
                            s_return(e_cast(CastType::String, e_var("value"))),
                        ],
                        vec![],
                        None,
                    ),
                    s_if(
                        e_binop(e_not(e_var("strict")), BinOp::And, e_binop(e_var("value"), BinOp::StrictEq, e_null())),
                        vec![
                            s_if(
                                e_binop(e_const("PHP_VERSION_ID"), BinOp::GtEq, e_int(80100)),
                                vec![
                                    s_expr(e_call("__elephc_builtin_deprecated", vec![e_binop(e_binop(e_binop(e_binop(e_binop(e_binop(e_binop(e_var("where"), BinOp::Concat, e_str("(): Passing null to parameter #")), BinOp::Concat, e_var("at")), BinOp::Concat, e_str(" ($")), BinOp::Concat, e_var("param")), BinOp::Concat, e_str(") of type ")), BinOp::Concat, e_var("type")), BinOp::Concat, e_str(" is deprecated"))])),
                                ],
                                vec![],
                                None,
                            ),
                            s_return(e_str("")),
                        ],
                        vec![],
                        None,
                    ),
                ],
                vec![],
                None,
            ),
            s_throw(e_new("TypeError", vec![e_binop(e_binop(e_binop(e_binop(e_binop(e_binop(e_binop(e_binop(e_binop(e_var("where"), BinOp::Concat, e_str("(): Argument #")), BinOp::Concat, e_var("at")), BinOp::Concat, e_str(" ($")), BinOp::Concat, e_var("param")), BinOp::Concat, e_str(") must be of type ")), BinOp::Concat, e_var("type")), BinOp::Concat, e_str(", ")), BinOp::Concat, e_call("__elephc_refl_given", vec![e_var("value")])), BinOp::Concat, e_str(" given"))])),
        ])
        .build()
}

/// `__elephc_refl_given` — transcribed from the PHP form.
fn decl_fn_elephc_refl_given() -> Stmt {
    function("__elephc_refl_given")
        .param("value", t_mixed())
        .returns(TypeExpr::Str)
        .body(vec![
            s_return(e_ternary(e_call("is_bool", vec![e_var("value")]), e_ternary(e_var("value"), e_str("true"), e_str("false")), e_call("get_debug_type", vec![e_var("value")]))),
        ])
        .build()
}

/// `__elephc_refl_property_text` — transcribed from the PHP form.
fn decl_fn_elephc_refl_property_text() -> Stmt {
    function("__elephc_refl_property_text")
        .param("class", t_mixed())
        .param("p", t_mixed())
        .param("indent", TypeExpr::Str)
        .returns(TypeExpr::Str)
        .body(vec![
            s_assign("flags", e_index(e_var("p"), e_str("flags"))),
            s_assign("out", e_binop(e_binop(e_call("__elephc_refl_indent_doc", vec![e_var("p"), e_var("indent")]), BinOp::Concat, e_var("indent")), BinOp::Concat, e_str("Property [ "))),
            s_if(
                e_binop(e_var("flags"), BinOp::BitAnd, e_int(64)),
                vec![
                    s_assign("out", e_binop(e_var("out"), BinOp::Concat, e_str("abstract "))),
                ],
                vec![],
                None,
            ),
            s_if(
                e_binop(e_var("flags"), BinOp::BitAnd, e_int(32)),
                vec![
                    s_assign("out", e_binop(e_var("out"), BinOp::Concat, e_str("final "))),
                ],
                vec![],
                None,
            ),
            s_assign("out", e_binop(e_var("out"), BinOp::Concat, e_binop(e_call("__elephc_refl_visibility", vec![e_var("flags")]), BinOp::Concat, e_str(" ")))),
            s_if(
                e_binop(e_var("flags"), BinOp::BitAnd, e_int(4096)),
                vec![
                    s_assign("out", e_binop(e_var("out"), BinOp::Concat, e_str("private(set) "))),
                ],
                vec![
                (e_binop(e_var("flags"), BinOp::BitAnd, e_int(2048)), vec![
                    s_assign("out", e_binop(e_var("out"), BinOp::Concat, e_str("protected(set) "))),
                ]),
            ],
                None,
            ),
            s_if(
                e_binop(e_var("flags"), BinOp::BitAnd, e_int(16)),
                vec![
                    s_assign("out", e_binop(e_var("out"), BinOp::Concat, e_str("static "))),
                ],
                vec![],
                None,
            ),
            s_if(
                e_binop(e_var("flags"), BinOp::BitAnd, e_int(128)),
                vec![
                    s_assign("out", e_binop(e_var("out"), BinOp::Concat, e_str("readonly "))),
                ],
                vec![],
                None,
            ),
            s_if(
                e_binop(e_var("flags"), BinOp::BitAnd, e_int(512)),
                vec![
                    s_assign("out", e_binop(e_var("out"), BinOp::Concat, e_str("virtual "))),
                ],
                vec![],
                None,
            ),
            s_if(
                e_call("isset", vec![e_index(e_var("p"), e_str("t"))]),
                vec![
                    s_assign("out", e_binop(e_var("out"), BinOp::Concat, e_binop(e_call("__elephc_refl_dump_type", vec![e_index(e_var("p"), e_str("t"))]), BinOp::Concat, e_str(" ")))),
                ],
                vec![],
                None,
            ),
            s_assign("out", e_binop(e_var("out"), BinOp::Concat, e_binop(e_str("$"), BinOp::Concat, e_index(e_var("p"), e_str("n"))))),
            s_if(
                e_call("isset", vec![e_index(e_var("p"), e_str("dv"))]),
                vec![
                    s_assign("out", e_binop(e_var("out"), BinOp::Concat, e_binop(e_str(" = "), BinOp::Concat, e_null_coalesce(e_index(e_var("p"), e_str("dt")), e_call("__elephc_refl_format", vec![e_call("__elephc_refl_x_value", vec![e_index(e_var("p"), e_str("dv"))])]))))),
                ],
                vec![
                (e_binop(e_binop(e_not(e_call("isset", vec![e_index(e_var("p"), e_str("t"))])), BinOp::And, e_not(e_call("isset", vec![e_index(e_var("p"), e_str("promoted"))]))), BinOp::And, e_not(e_binop(e_var("flags"), BinOp::BitAnd, e_int(512)))), vec![
                    s_assign("out", e_binop(e_var("out"), BinOp::Concat, e_str(" = NULL"))),
                ]),
            ],
                None,
            ),
            s_if(
                e_binop(e_call("isset", vec![e_index(e_var("p"), e_str("get"))]), BinOp::Or, e_call("isset", vec![e_index(e_var("p"), e_str("set"))])),
                vec![
                    s_assign("out", e_binop(e_var("out"), BinOp::Concat, e_str(" {"))),
                    s_foreach(e_array(vec![e_str("get"), e_str("set")]), None, "kind", vec![
                        s_if(
                            e_not(e_call("isset", vec![e_index(e_var("p"), e_var("kind"))])),
                            vec![
                                s_continue(1),
                            ],
                            vec![],
                            None,
                        ),
                        s_assign("final", e_binop(e_binop(e_call("is_int", vec![e_index(e_var("p"), e_var("kind"))]), BinOp::And, e_binop(e_index(e_index(e_index(e_var("class"), e_str("m")), e_index(e_var("p"), e_var("kind"))), e_str("flags")), BinOp::BitAnd, e_int(32))), BinOp::And, e_not(e_binop(e_var("flags"), BinOp::BitAnd, e_int(32))))),
                        s_assign("out", e_binop(e_var("out"), BinOp::Concat, e_ternary(e_var("final"), e_binop(e_binop(e_str(" final "), BinOp::Concat, e_var("kind")), BinOp::Concat, e_str(";")), e_binop(e_binop(e_str(" "), BinOp::Concat, e_var("kind")), BinOp::Concat, e_str(";"))))),
                    ]),
                    s_assign("out", e_binop(e_var("out"), BinOp::Concat, e_str(" }"))),
                ],
                vec![],
                None,
            ),
            s_return(e_binop(e_var("out"), BinOp::Concat, e_str(" ]\n"))),
        ])
        .build()
}

/// `ReflectionProperty` — transcribed from the PHP form.
fn decl_class_reflectionproperty() -> Stmt {
    class("ReflectionProperty")
        .implements("Stringable")
        .implements("Reflector")
        .constant("IS_STATIC", e_int(16))
        .constant_type(TypeExpr::Int)
        .constant("IS_READONLY", e_int(128))
        .constant_type(TypeExpr::Int)
        .constant("IS_PUBLIC", e_int(1))
        .constant_type(TypeExpr::Int)
        .constant("IS_PROTECTED", e_int(2))
        .constant_type(TypeExpr::Int)
        .constant("IS_PRIVATE", e_int(4))
        .constant_type(TypeExpr::Int)
        .constant("IS_ABSTRACT", e_int(64))
        .constant_type(TypeExpr::Int)
        .constant("IS_PROTECTED_SET", e_int(2048))
        .constant_type(TypeExpr::Int)
        .constant("IS_PRIVATE_SET", e_int(4096))
        .constant_type(TypeExpr::Int)
        .constant("IS_VIRTUAL", e_int(512))
        .constant_type(TypeExpr::Int)
        .constant("IS_FINAL", e_int(32))
        .constant_type(TypeExpr::Int)
        .prop("name", TypeExpr::Str, None)
        .prop("class", TypeExpr::Str, None)
        .protected_prop("__p", t_mixed(), None)
        .protected_prop("__c", t_mixed(), None)
        .protected_prop("__i", TypeExpr::Int, Some(e_int(0)))
        .protected_prop("__n", TypeExpr::Str, None)
        .method(
            method("__clone")
                .private()
                .returns(TypeExpr::Void),
        )
        .method(
            method("__construct")
                .param("class", t_mixed())
                .param_attr_with("__ElephcType", vec![e_str("object|string")])
                .param("property", TypeExpr::Str)
                .body(vec![
                    s_assign("class", e_call("__elephc_refl_arg", vec![e_var("class"), e_str("object|string"), e_str("ReflectionProperty::__construct"), e_int(1), e_str("class")])),
                    s_assign("record", e_call("__elephc_refl_need_class", vec![e_call("__elephc_refl_class_of", vec![e_var("class")]), e_int(0)])),
                    s_assign("entry", e_null_coalesce(e_index(e_call("__elephc_refl_properties", vec![e_var("record")]), e_var("property")), e_null())),
                    s_if(
                        e_binop(e_var("entry"), BinOp::StrictNotEq, e_null()),
                        vec![
                            s_assign("owner", e_call("__elephc_refl_class", vec![e_index(e_var("entry"), e_int(0))])),
                            s_assign("p", e_index(e_index(e_var("owner"), e_str("p")), e_index(e_var("entry"), e_int(1)))),
                            s_if(
                                e_binop(e_not(e_binop(e_index(e_var("p"), e_str("flags")), BinOp::BitAnd, e_int(4))), BinOp::Or, e_binop(e_index(e_var("owner"), e_str("n")), BinOp::StrictEq, e_index(e_var("record"), e_str("n")))),
                                vec![
                                    s_prop_assign(e_this(), "__c", e_var("owner")),
                                    s_prop_assign(e_this(), "__p", e_var("p")),
                                    s_prop_assign(e_this(), "__i", e_index(e_var("entry"), e_int(1))),
                                    s_prop_assign(e_this(), "name", e_index(e_var("p"), e_str("n"))),
                                    s_prop_assign(e_this(), "__n", e_this_prop("name")),
                                    s_prop_assign(e_this(), "class", e_index(e_var("owner"), e_str("n"))),
                                    s_return_void(),
                                ],
                                vec![],
                                None,
                            ),
                        ],
                        vec![],
                        None,
                    ),
                    s_if(
                        e_binop(e_call("is_object", vec![e_var("class")]), BinOp::And, e_call("__elephc_refl_has_dynamic", vec![e_var("class"), e_var("property")])),
                        vec![
                            s_prop_assign(e_this(), "__c", e_var("record")),
                            s_prop_assign(e_this(), "__p", e_null()),
                            s_prop_assign(e_this(), "name", e_var("property")),
                            s_prop_assign(e_this(), "__n", e_this_prop("name")),
                            s_prop_assign(e_this(), "class", e_index(e_var("record"), e_str("n"))),
                            s_return_void(),
                        ],
                        vec![],
                        None,
                    ),
                    s_throw(e_new("ReflectionException", vec![e_binop(e_binop(e_binop(e_binop(e_str("Property "), BinOp::Concat, e_index(e_var("record"), e_str("n"))), BinOp::Concat, e_str("::$")), BinOp::Concat, e_var("property")), BinOp::Concat, e_str(" does not exist"))])),
                ]),
        )
        .method(
            method("__toString")
                .returns(TypeExpr::Str)
                .body(vec![
                    s_if(
                        e_binop(e_this_prop("__p"), BinOp::StrictEq, e_null()),
                        vec![
                            s_return(e_binop(e_binop(e_str("Property [ <dynamic> public $"), BinOp::Concat, e_this_prop("__n")), BinOp::Concat, e_str(" ]\n"))),
                        ],
                        vec![],
                        None,
                    ),
                    s_return(e_call("__elephc_refl_property_text", vec![e_this_prop("__c"), e_this_prop("__p"), e_str("")])),
                ]),
        )
        .method(
            method("__elephc_flags")
                .protected()
                .returns(TypeExpr::Int)
                .body(vec![
                    s_return(e_ternary(e_binop(e_this_prop("__p"), BinOp::StrictEq, e_null()), e_int(1), e_index(e_this_prop("__p"), e_str("flags")))),
                ]),
        )
        .method(
            method("getName")
                .returns(TypeExpr::Str)
                .body(vec![
                    s_return(e_this_prop("__n")),
                ]),
        )
        .method(
            method("getMangledName")
                .returns(TypeExpr::Str)
                .body(vec![
                    s_assign("flags", e_method_call(e_this(), "__elephc_flags", vec![])),
                    s_if(
                        e_binop(e_var("flags"), BinOp::BitAnd, e_int(4)),
                        vec![
                            s_return(e_binop(e_binop(e_binop(e_str("\0"), BinOp::Concat, e_index(e_this_prop("__c"), e_str("n"))), BinOp::Concat, e_str("\0")), BinOp::Concat, e_this_prop("__n"))),
                        ],
                        vec![],
                        None,
                    ),
                    s_return(e_ternary(e_binop(e_var("flags"), BinOp::BitAnd, e_int(2)), e_binop(e_str("\0*\0"), BinOp::Concat, e_this_prop("__n")), e_this_prop("__n"))),
                ]),
        )
        .method(
            method("__elephc_receiver")
                .protected()
                .param("object", t_mixed())
                .param("method", TypeExpr::Str)
                .returns(t_class("object"))
                .body(vec![
                    s_if(
                        e_binop(e_var("object"), BinOp::StrictEq, e_null()),
                        vec![
                            s_throw(e_new("TypeError", vec![e_binop(e_binop(e_str("ReflectionProperty::"), BinOp::Concat, e_var("method")), BinOp::Concat, e_str("(): Argument #1 ($object) must be provided for instance properties"))])),
                        ],
                        vec![],
                        None,
                    ),
                    s_if(
                        e_not(e_call("__elephc_refl_is_instance", vec![e_var("object"), e_this_prop("__c")])),
                        vec![
                            s_throw(e_new("ReflectionException", vec![e_str("Given object is not an instance of the class this property was declared in")])),
                        ],
                        vec![],
                        None,
                    ),
                    s_return(e_var("object")),
                ]),
        )
        .method(
            method("getValue")
                .param_default("object", t_mixed(), e_null())
                .param_attr_with("__ElephcType", vec![e_str("?object")])
                .returns(t_mixed())
                .body(vec![
                    s_assign("object", e_call("__elephc_refl_arg", vec![e_var("object"), e_str("?object"), e_str("ReflectionProperty::getValue"), e_int(1), e_str("object")])),
                    s_if(
                        e_binop(e_method_call(e_this(), "__elephc_flags", vec![]), BinOp::BitAnd, e_int(16)),
                        vec![
                            s_if(
                                e_not(e_call("__elephc_refl_x_initialized", vec![e_index(e_this_prop("__c"), e_str("id")), e_this_prop("__i"), e_null()])),
                                vec![
                                    s_throw(e_new("Error", vec![e_binop(e_binop(e_binop(e_binop(e_str("Typed static property "), BinOp::Concat, e_index(e_this_prop("__c"), e_str("n"))), BinOp::Concat, e_str("::$")), BinOp::Concat, e_this_prop("__n")), BinOp::Concat, e_str(" must not be accessed before initialization"))])),
                                ],
                                vec![],
                                None,
                            ),
                            s_return(e_call("__elephc_refl_x_get", vec![e_index(e_this_prop("__c"), e_str("id")), e_this_prop("__i"), e_null()])),
                        ],
                        vec![],
                        None,
                    ),
                    s_assign("object", e_method_call(e_this(), "__elephc_receiver", vec![e_var("object"), e_str("getValue")])),
                    s_if(
                        e_binop(e_this_prop("__p"), BinOp::StrictEq, e_null()),
                        vec![
                            s_return(e_call("__elephc_refl_read_dynamic", vec![e_var("object"), e_this_prop("__n")])),
                        ],
                        vec![],
                        None,
                    ),
                    s_if(
                        e_binop(e_binop(e_binop(e_not(e_call("isset", vec![e_index(e_this_prop("__p"), e_str("t"))])), BinOp::And, e_not(e_binop(e_index(e_this_prop("__p"), e_str("flags")), BinOp::BitAnd, e_int(512)))), BinOp::And, e_not(e_call("__elephc_refl_x_initialized", vec![e_index(e_this_prop("__c"), e_str("id")), e_this_prop("__i"), e_var("object")]))), BinOp::And, e_call("isset", vec![e_index(e_call("__elephc_refl_methods", vec![e_this_prop("__c")]), e_str("__get"))])),
                        vec![
                            s_return(e_call("__elephc_refl_read", vec![e_var("object"), e_this_prop("__n")])),
                        ],
                        vec![],
                        None,
                    ),
                    s_return(e_call("__elephc_refl_x_get", vec![e_index(e_this_prop("__c"), e_str("id")), e_this_prop("__i"), e_var("object")])),
                ]),
        )
        .method(
            method("setValue")
                .param("objectOrValue", t_mixed())
                .param_default("value", t_mixed(), e_null())
                .param_attr_with("__ElephcType", vec![e_str("mixed"), e_str("required by the caller")])
                .returns(TypeExpr::Void)
                .body(vec![
                    s_if(
                        e_binop(e_method_call(e_this(), "__elephc_flags", vec![]), BinOp::BitAnd, e_int(16)),
                        vec![
                            s_assign("n", e_call("func_num_args", vec![])),
                            s_if(
                                e_binop(e_var("n"), BinOp::Lt, e_int(2)),
                                vec![
                                    s_if(
                                        e_binop(e_const("PHP_VERSION_ID"), BinOp::GtEq, e_int(80300)),
                                        vec![
                                            s_expr(e_call("__elephc_builtin_deprecated", vec![e_str("Calling ReflectionProperty::setValue() with a single argument is deprecated")])),
                                        ],
                                        vec![],
                                        None,
                                    ),
                                    s_assign("value", e_var("objectOrValue")),
                                ],
                                vec![
                                (e_binop(e_binop(e_binop(e_const("PHP_VERSION_ID"), BinOp::GtEq, e_int(80300)), BinOp::And, e_binop(e_var("objectOrValue"), BinOp::StrictNotEq, e_null())), BinOp::And, e_not(e_call("is_object", vec![e_var("objectOrValue")]))), vec![
                                    s_expr(e_call("__elephc_builtin_deprecated", vec![e_str("Calling ReflectionProperty::setValue() with a 1st argument which is not null or an object is deprecated")])),
                                ]),
                            ],
                                None,
                            ),
                            s_expr(e_call("__elephc_refl_x_set", vec![e_index(e_this_prop("__c"), e_str("id")), e_this_prop("__i"), e_null(), e_var("value")])),
                            s_return_void(),
                        ],
                        vec![],
                        None,
                    ),
                    s_if(
                        e_binop(e_call("func_num_args", vec![]), BinOp::Lt, e_int(2)),
                        vec![
                            s_throw(e_new("ArgumentCountError", vec![e_str("ReflectionProperty::setValue() expects exactly 2 arguments, 1 given")])),
                        ],
                        vec![],
                        None,
                    ),
                    s_if(
                        e_not(e_call("is_object", vec![e_var("objectOrValue")])),
                        vec![
                            s_throw(e_new("TypeError", vec![e_binop(e_binop(e_str("ReflectionProperty::setValue(): Argument #1 ($objectOrValue) must be of type object, "), BinOp::Concat, e_call("__elephc_refl_given", vec![e_var("objectOrValue")])), BinOp::Concat, e_str(" given"))])),
                        ],
                        vec![],
                        None,
                    ),
                    s_if(
                        e_binop(e_binop(e_this_prop("__p"), BinOp::StrictEq, e_null()), BinOp::Or, e_not(e_call("__elephc_refl_is_instance", vec![e_var("objectOrValue"), e_this_prop("__c")]))),
                        vec![
                            s_assign("name", e_this_prop("__n")),
                            s_expr(e_assign(e_dyn_prop(e_var("objectOrValue"), e_var("name")), e_var("value"))),
                            s_return_void(),
                        ],
                        vec![],
                        None,
                    ),
                    s_if(
                        e_binop(e_index(e_this_prop("__c"), e_str("kind")), BinOp::StrictEq, e_str("e")),
                        vec![
                            s_throw(e_new("Error", vec![e_binop(e_binop(e_binop(e_str("Cannot modify readonly property "), BinOp::Concat, e_index(e_this_prop("__c"), e_str("n"))), BinOp::Concat, e_str("::$")), BinOp::Concat, e_this_prop("__n"))])),
                        ],
                        vec![],
                        None,
                    ),
                    s_expr(e_call("__elephc_refl_x_set", vec![e_index(e_this_prop("__c"), e_str("id")), e_this_prop("__i"), e_var("objectOrValue"), e_var("value")])),
                ]),
        )
        .method(
            method("__elephc_effective")
                .protected()
                .param("object", t_class("object"))
                .returns(t_class("self"))
                .body(vec![
                    s_if(
                        e_binop(e_method_call(e_this(), "__elephc_flags", vec![]), BinOp::BitAnd, e_int(4)),
                        vec![
                            s_return(e_this()),
                        ],
                        vec![],
                        None,
                    ),
                    s_assign("class", e_call("__elephc_refl_class", vec![e_call("get_class", vec![e_var("object")])])),
                    s_if(
                        e_binop(e_binop(e_var("class"), BinOp::StrictEq, e_null()), BinOp::Or, e_binop(e_index(e_var("class"), e_str("n")), BinOp::StrictEq, e_index(e_this_prop("__c"), e_str("n")))),
                        vec![
                            s_return(e_this()),
                        ],
                        vec![],
                        None,
                    ),
                    s_assign("entry", e_null_coalesce(e_index(e_call("__elephc_refl_properties", vec![e_var("class")]), e_this_prop("__n")), e_null())),
                    s_if(
                        e_ternary(e_binop(e_var("entry"), BinOp::StrictEq, e_null()), e_binop(e_this_prop("__p"), BinOp::StrictEq, e_null()), e_binop(e_index(e_var("entry"), e_int(0)), BinOp::StrictEq, e_index(e_this_prop("__c"), e_str("n")))),
                        vec![
                            s_return(e_this()),
                        ],
                        vec![],
                        None,
                    ),
                    s_assign("out", e_call("__elephc_refl_op_alloc", vec![e_str("ReflectionProperty")])),
                    s_expr(e_method_call(e_var("out"), "__elephc_become", vec![e_ternary(e_binop(e_var("entry"), BinOp::StrictEq, e_null()), e_this_prop("__c"), e_call("__elephc_refl_class", vec![e_index(e_var("entry"), e_int(0))])), e_ternary(e_binop(e_var("entry"), BinOp::StrictEq, e_null()), e_neg(e_int(1)), e_index(e_var("entry"), e_int(1))), e_this_prop("__n")])),
                    s_return(e_var("out")),
                ]),
        )
        .method(
            method("__elephc_become")
                .protected()
                .param("class", t_mixed())
                .param("index", TypeExpr::Int)
                .param("name", TypeExpr::Str)
                .returns(TypeExpr::Void)
                .body(vec![
                    s_prop_assign(e_this(), "__c", e_var("class")),
                    s_prop_assign(e_this(), "__p", e_ternary(e_binop(e_var("index"), BinOp::Lt, e_int(0)), e_null(), e_index(e_index(e_var("class"), e_str("p")), e_var("index")))),
                    s_prop_assign(e_this(), "__i", e_var("index")),
                    s_prop_assign(e_this(), "__n", e_var("name")),
                    s_prop_assign(e_this(), "name", e_var("name")),
                    s_prop_assign(e_this(), "class", e_index(e_var("class"), e_str("n"))),
                ]),
        )
        .method(
            method("getRawValue")
                .param("object", t_class("object"))
                .returns(t_mixed())
                .body(vec![
                    s_expr(e_method_call(e_this(), "__elephc_receiver", vec![e_var("object"), e_str("getRawValue")])),
                    s_return(e_method_call(e_method_call(e_this(), "__elephc_effective", vec![e_var("object")]), "__elephc_raw", vec![e_var("object")])),
                ]),
        )
        .method(
            method("__elephc_raw")
                .protected()
                .param("object", t_class("object"))
                .returns(t_mixed())
                .body(vec![
                    s_if(
                        e_binop(e_method_call(e_this(), "__elephc_flags", vec![]), BinOp::BitAnd, e_int(16)),
                        vec![
                            s_throw(e_new("ReflectionException", vec![e_str("May not use getRawValue on static properties")])),
                        ],
                        vec![],
                        None,
                    ),
                    s_if(
                        e_binop(e_this_prop("__p"), BinOp::StrictEq, e_null()),
                        vec![
                            s_return(e_call("__elephc_refl_read_dynamic", vec![e_var("object"), e_this_prop("__n")])),
                        ],
                        vec![],
                        None,
                    ),
                    s_if(
                        e_binop(e_index(e_this_prop("__p"), e_str("flags")), BinOp::BitAnd, e_int(512)),
                        vec![
                            s_assign("path", e_binop(e_binop(e_call("get_class", vec![e_var("object")]), BinOp::Concat, e_str("::$")), BinOp::Concat, e_this_prop("__n"))),
                            s_throw(e_new("Error", vec![e_ternary(e_binop(e_method_call(e_this(), "__elephc_hook", vec![e_str("get")]), BinOp::StrictEq, e_null()), e_binop(e_binop(e_str("Property "), BinOp::Concat, e_var("path")), BinOp::Concat, e_str(" is write-only")), e_binop(e_str("Must not read from virtual property "), BinOp::Concat, e_var("path")))])),
                        ],
                        vec![],
                        None,
                    ),
                    s_if(
                        e_binop(e_not(e_call("isset", vec![e_index(e_this_prop("__p"), e_str("get"))])), BinOp::And, e_not(e_call("isset", vec![e_index(e_this_prop("__p"), e_str("set"))]))),
                        vec![
                            s_return(e_call("__elephc_refl_x_get", vec![e_index(e_this_prop("__c"), e_str("id")), e_this_prop("__i"), e_var("object")])),
                        ],
                        vec![],
                        None,
                    ),
                    s_if(
                        e_not(e_call("__elephc_refl_x_initialized", vec![e_index(e_this_prop("__c"), e_str("id")), e_this_prop("__i"), e_var("object")])),
                        vec![
                            s_throw(e_new("Error", vec![e_binop(e_binop(e_binop(e_binop(e_str("Typed property "), BinOp::Concat, e_index(e_this_prop("__c"), e_str("n"))), BinOp::Concat, e_str("::$")), BinOp::Concat, e_this_prop("__n")), BinOp::Concat, e_str(" must not be accessed before initialization"))])),
                        ],
                        vec![],
                        None,
                    ),
                    s_return(e_call("__elephc_refl_x_get", vec![e_index(e_this_prop("__c"), e_str("id")), e_binop(e_neg(e_int(1)), BinOp::Sub, e_this_prop("__i")), e_var("object")])),
                ]),
        )
        .method(
            method("setRawValue")
                .param("object", t_class("object"))
                .param("value", t_mixed())
                .returns(TypeExpr::Void)
                .body(vec![
                    s_expr(e_method_call(e_this(), "__elephc_receiver", vec![e_var("object"), e_str("setRawValue")])),
                    s_expr(e_method_call(e_method_call(e_this(), "__elephc_effective", vec![e_var("object")]), "__elephc_store", vec![e_var("object"), e_var("value")])),
                ]),
        )
        .method(
            method("__elephc_store")
                .protected()
                .param("object", t_class("object"))
                .param("value", t_mixed())
                .returns(TypeExpr::Void)
                .body(vec![
                    s_if(
                        e_binop(e_method_call(e_this(), "__elephc_flags", vec![]), BinOp::BitAnd, e_int(16)),
                        vec![
                            s_throw(e_new("ReflectionException", vec![e_str("May not use setRawValue on static properties")])),
                        ],
                        vec![],
                        None,
                    ),
                    s_if(
                        e_binop(e_this_prop("__p"), BinOp::StrictEq, e_null()),
                        vec![
                            s_assign("name", e_this_prop("__n")),
                            s_expr(e_assign(e_dyn_prop(e_var("object"), e_var("name")), e_var("value"))),
                            s_return_void(),
                        ],
                        vec![],
                        None,
                    ),
                    s_if(
                        e_binop(e_index(e_this_prop("__p"), e_str("flags")), BinOp::BitAnd, e_int(512)),
                        vec![
                            s_assign("path", e_binop(e_binop(e_call("get_class", vec![e_var("object")]), BinOp::Concat, e_str("::$")), BinOp::Concat, e_this_prop("__n"))),
                            s_throw(e_new("Error", vec![e_ternary(e_binop(e_method_call(e_this(), "__elephc_hook", vec![e_str("set")]), BinOp::StrictEq, e_null()), e_binop(e_binop(e_str("Property "), BinOp::Concat, e_var("path")), BinOp::Concat, e_str(" is read-only")), e_binop(e_str("Must not write to virtual property "), BinOp::Concat, e_var("path")))])),
                        ],
                        vec![],
                        None,
                    ),
                    s_assign("hooked", e_binop(e_call("isset", vec![e_index(e_this_prop("__p"), e_str("get"))]), BinOp::Or, e_call("isset", vec![e_index(e_this_prop("__p"), e_str("set"))]))),
                    s_expr(e_call("__elephc_refl_x_set", vec![e_index(e_this_prop("__c"), e_str("id")), e_ternary(e_var("hooked"), e_binop(e_neg(e_int(1)), BinOp::Sub, e_this_prop("__i")), e_this_prop("__i")), e_var("object"), e_var("value")])),
                ]),
        )
        .method(
            method("__elephc_lazy")
                .protected()
                .param("object", t_class("object"))
                .param("method", TypeExpr::Str)
                .returns(TypeExpr::Void)
                .body(vec![
                    s_if(
                        e_not(e_call("__elephc_refl_is_instance", vec![e_var("object"), e_this_prop("__c")])),
                        vec![
                            s_throw(e_new("TypeError", vec![e_binop(e_binop(e_binop(e_binop(e_binop(e_binop(e_str("ReflectionProperty::"), BinOp::Concat, e_var("method")), BinOp::Concat, e_str("(): Argument #1 ($object) must be of type ")), BinOp::Concat, e_index(e_this_prop("__c"), e_str("n"))), BinOp::Concat, e_str(", ")), BinOp::Concat, e_call("get_class", vec![e_var("object")])), BinOp::Concat, e_str(" given"))])),
                        ],
                        vec![],
                        None,
                    ),
                    s_assign("that", e_method_call(e_this(), "__elephc_effective", vec![e_var("object")])),
                    s_assign("flags", e_method_call(e_var("that"), "__elephc_flags", vec![])),
                    s_assign("kind", e_ternary(e_binop(e_prop(e_var("that"), "__p"), BinOp::StrictEq, e_null()), e_str("dynamic"), e_ternary(e_binop(e_var("flags"), BinOp::BitAnd, e_int(16)), e_str("static"), e_ternary(e_binop(e_var("flags"), BinOp::BitAnd, e_int(512)), e_str("virtual"), e_str(""))))),
                    s_if(
                        e_binop(e_var("kind"), BinOp::StrictNotEq, e_str("")),
                        vec![
                            s_throw(e_new("ReflectionException", vec![e_binop(e_binop(e_binop(e_binop(e_binop(e_binop(e_binop(e_str("Can not use "), BinOp::Concat, e_var("method")), BinOp::Concat, e_str(" on ")), BinOp::Concat, e_var("kind")), BinOp::Concat, e_str(" property ")), BinOp::Concat, e_index(e_prop(e_var("that"), "__c"), e_str("n"))), BinOp::Concat, e_str("::$")), BinOp::Concat, e_this_prop("__n"))])),
                        ],
                        vec![],
                        None,
                    ),
                ]),
        )
        .method(
            method("setRawValueWithoutLazyInitialization")
                .param("object", t_class("object"))
                .param("value", t_mixed())
                .returns(TypeExpr::Void)
                .body(vec![
                    s_expr(e_method_call(e_this(), "__elephc_lazy", vec![e_var("object"), e_str("setRawValueWithoutLazyInitialization")])),
                    s_expr(e_method_call(e_this(), "setRawValue", vec![e_var("object"), e_var("value")])),
                ]),
        )
        .method(
            method("skipLazyInitialization")
                .param("object", t_class("object"))
                .returns(TypeExpr::Void)
                .body(vec![
                    s_expr(e_method_call(e_this(), "__elephc_lazy", vec![e_var("object"), e_str("skipLazyInitialization")])),
                ]),
        )
        .method(
            method("isLazy")
                .param("object", t_class("object"))
                .keep_unread_params()
                .returns(TypeExpr::Bool)
                .body(vec![
                    s_return(e_bool(false)),
                ]),
        )
        .method(
            method("isInitialized")
                .param_default("object", t_mixed(), e_null())
                .param_attr_with("__ElephcType", vec![e_str("?object")])
                .returns(TypeExpr::Bool)
                .body(vec![
                    s_assign("object", e_call("__elephc_refl_arg", vec![e_var("object"), e_str("?object"), e_str("ReflectionProperty::isInitialized"), e_int(1), e_str("object")])),
                    s_if(
                        e_binop(e_method_call(e_this(), "__elephc_flags", vec![]), BinOp::BitAnd, e_int(16)),
                        vec![
                            s_return(e_call("__elephc_refl_x_initialized", vec![e_index(e_this_prop("__c"), e_str("id")), e_this_prop("__i"), e_null()])),
                        ],
                        vec![],
                        None,
                    ),
                    s_assign("object", e_method_call(e_this(), "__elephc_receiver", vec![e_var("object"), e_str("isInitialized")])),
                    s_if(
                        e_binop(e_this_prop("__p"), BinOp::StrictEq, e_null()),
                        vec![
                            s_return(e_call("__elephc_refl_has_dynamic", vec![e_var("object"), e_this_prop("__n")])),
                        ],
                        vec![],
                        None,
                    ),
                    s_if(
                        e_binop(e_index(e_this_prop("__p"), e_str("flags")), BinOp::BitAnd, e_int(512)),
                        vec![
                            s_return(e_bool(true)),
                        ],
                        vec![],
                        None,
                    ),
                    s_return(e_call("__elephc_refl_x_initialized", vec![e_index(e_this_prop("__c"), e_str("id")), e_this_prop("__i"), e_var("object")])),
                ]),
        )
        .method(
            method("isPublic")
                .returns(TypeExpr::Bool)
                .body(vec![
                    s_return(e_binop(e_binop(e_method_call(e_this(), "__elephc_flags", vec![]), BinOp::BitAnd, e_int(1)), BinOp::StrictNotEq, e_int(0))),
                ]),
        )
        .method(
            method("isPrivate")
                .returns(TypeExpr::Bool)
                .body(vec![
                    s_return(e_binop(e_binop(e_method_call(e_this(), "__elephc_flags", vec![]), BinOp::BitAnd, e_int(4)), BinOp::StrictNotEq, e_int(0))),
                ]),
        )
        .method(
            method("isProtected")
                .returns(TypeExpr::Bool)
                .body(vec![
                    s_return(e_binop(e_binop(e_method_call(e_this(), "__elephc_flags", vec![]), BinOp::BitAnd, e_int(2)), BinOp::StrictNotEq, e_int(0))),
                ]),
        )
        .method(
            method("isPrivateSet")
                .returns(TypeExpr::Bool)
                .body(vec![
                    s_return(e_binop(e_binop(e_method_call(e_this(), "__elephc_flags", vec![]), BinOp::BitAnd, e_int(4096)), BinOp::StrictNotEq, e_int(0))),
                ]),
        )
        .method(
            method("isProtectedSet")
                .returns(TypeExpr::Bool)
                .body(vec![
                    s_return(e_binop(e_binop(e_method_call(e_this(), "__elephc_flags", vec![]), BinOp::BitAnd, e_int(2048)), BinOp::StrictNotEq, e_int(0))),
                ]),
        )
        .method(
            method("isStatic")
                .returns(TypeExpr::Bool)
                .body(vec![
                    s_return(e_binop(e_binop(e_method_call(e_this(), "__elephc_flags", vec![]), BinOp::BitAnd, e_int(16)), BinOp::StrictNotEq, e_int(0))),
                ]),
        )
        .method(
            method("isReadOnly")
                .returns(TypeExpr::Bool)
                .body(vec![
                    s_return(e_binop(e_binop(e_method_call(e_this(), "__elephc_flags", vec![]), BinOp::BitAnd, e_int(128)), BinOp::StrictNotEq, e_int(0))),
                ]),
        )
        .method(
            method("isDefault")
                .returns(TypeExpr::Bool)
                .body(vec![
                    s_return(e_binop(e_this_prop("__p"), BinOp::StrictNotEq, e_null())),
                ]),
        )
        .method(
            method("isDynamic")
                .returns(TypeExpr::Bool)
                .body(vec![
                    s_return(e_binop(e_this_prop("__p"), BinOp::StrictEq, e_null())),
                ]),
        )
        .method(
            method("isAbstract")
                .returns(TypeExpr::Bool)
                .body(vec![
                    s_return(e_binop(e_binop(e_method_call(e_this(), "__elephc_flags", vec![]), BinOp::BitAnd, e_int(64)), BinOp::StrictNotEq, e_int(0))),
                ]),
        )
        .method(
            method("isVirtual")
                .returns(TypeExpr::Bool)
                .body(vec![
                    s_return(e_binop(e_binop(e_method_call(e_this(), "__elephc_flags", vec![]), BinOp::BitAnd, e_int(512)), BinOp::StrictNotEq, e_int(0))),
                ]),
        )
        .method(
            method("isPromoted")
                .returns(TypeExpr::Bool)
                .body(vec![
                    s_return(e_call("isset", vec![e_index(e_this_prop("__p"), e_str("promoted"))])),
                ]),
        )
        .method(
            method("isFinal")
                .returns(TypeExpr::Bool)
                .body(vec![
                    s_return(e_binop(e_binop(e_method_call(e_this(), "__elephc_flags", vec![]), BinOp::BitAnd, e_int(32)), BinOp::StrictNotEq, e_int(0))),
                ]),
        )
        .method(
            method("getModifiers")
                .returns(TypeExpr::Int)
                .body(vec![
                    s_return(e_method_call(e_this(), "__elephc_flags", vec![])),
                ]),
        )
        .method(
            method("getDeclaringClass")
                .returns(t_class("ReflectionClass"))
                .body(vec![
                    s_return(e_call("__elephc_refl_make_class", vec![e_index(e_this_prop("__c"), e_str("n"))])),
                ]),
        )
        .method(
            method("getDocComment")
                .returns(t_union(vec![TypeExpr::Str, TypeExpr::False]))
                .body(vec![
                    s_return(e_null_coalesce(e_index(e_this_prop("__p"), e_str("doc")), e_bool(false))),
                ]),
        )
        .method(
            method("setAccessible")
                .attributed(attr("\\Deprecated", vec![e_named_arg("since", e_str("8.5")), e_named_arg("message", e_str("as it has no effect since PHP 8.1"))]))
                .param("accessible", TypeExpr::Bool)
                .keep_unread_params()
                .returns(TypeExpr::Void)
                .body(vec![
                    s_if(
                        e_binop(e_const("PHP_VERSION_ID"), BinOp::GtEq, e_int(80500)),
                        vec![
                            s_expr(e_call("__elephc_builtin_deprecated", vec![e_str("Method ReflectionProperty::setAccessible() is deprecated since 8.5, as it has no effect since PHP 8.1")])),
                        ],
                        vec![],
                        None,
                    ),
                ]),
        )
        .method(
            method("getType")
                .returns(t_nullable(t_class("ReflectionType")))
                .body(vec![
                    s_return(e_call("__elephc_refl_type", vec![e_null_coalesce(e_index(e_this_prop("__p"), e_str("t")), e_null())])),
                ]),
        )
        .method(
            method("getSettableType")
                .returns(t_nullable(t_class("ReflectionType")))
                .body(vec![
                    s_if(
                        e_binop(e_this_prop("__p"), BinOp::StrictEq, e_null()),
                        vec![
                            s_return(e_null()),
                        ],
                        vec![],
                        None,
                    ),
                    s_if(
                        e_binop(e_binop(e_index(e_this_prop("__p"), e_str("flags")), BinOp::BitAnd, e_int(512)), BinOp::And, e_not(e_call("isset", vec![e_index(e_this_prop("__p"), e_str("set"))]))),
                        vec![
                            s_return(e_call("__elephc_refl_type", vec![e_str("never")])),
                        ],
                        vec![],
                        None,
                    ),
                    s_return(e_call("__elephc_refl_type", vec![e_null_coalesce(e_index(e_this_prop("__p"), e_str("st")), e_null_coalesce(e_index(e_this_prop("__p"), e_str("t")), e_null()))])),
                ]),
        )
        .method(
            method("hasType")
                .returns(TypeExpr::Bool)
                .body(vec![
                    s_return(e_call("isset", vec![e_index(e_this_prop("__p"), e_str("t"))])),
                ]),
        )
        .method(
            method("hasDefaultValue")
                .returns(TypeExpr::Bool)
                .body(vec![
                    s_if(
                        e_binop(e_binop(e_binop(e_this_prop("__p"), BinOp::StrictEq, e_null()), BinOp::Or, e_call("isset", vec![e_index(e_this_prop("__p"), e_str("promoted"))])), BinOp::Or, e_binop(e_index(e_this_prop("__p"), e_str("flags")), BinOp::BitAnd, e_int(512))),
                        vec![
                            s_return(e_bool(false)),
                        ],
                        vec![],
                        None,
                    ),
                    s_return(e_binop(e_call("isset", vec![e_index(e_this_prop("__p"), e_str("dv"))]), BinOp::Or, e_not(e_call("isset", vec![e_index(e_this_prop("__p"), e_str("t"))])))),
                ]),
        )
        .method(
            method("getDefaultValue")
                .returns(t_mixed())
                .body(vec![
                    s_if(
                        e_binop(e_binop(e_const("PHP_VERSION_ID"), BinOp::GtEq, e_int(80500)), BinOp::And, e_not(e_method_call(e_this(), "hasDefaultValue", vec![]))),
                        vec![
                            s_expr(e_call("__elephc_builtin_deprecated", vec![e_str("ReflectionProperty::getDefaultValue() for a property without a default value is deprecated, use ReflectionProperty::hasDefaultValue() to check if the default value exists")])),
                        ],
                        vec![],
                        None,
                    ),
                    s_return(e_ternary(e_call("isset", vec![e_index(e_this_prop("__p"), e_str("dv"))]), e_call("__elephc_refl_x_value", vec![e_index(e_this_prop("__p"), e_str("dv"))]), e_null())),
                ]),
        )
        .method(
            method("getAttributes")
                .param_default("name", t_nullable(TypeExpr::Str), e_null())
                .param_default("flags", TypeExpr::Int, e_int(0))
                .returns(t_array())
                .body(vec![
                    s_return(e_call("__elephc_refl_attributes", vec![e_null_coalesce(e_index(e_this_prop("__p"), e_str("attr")), e_null()), e_int(8), e_var("name"), e_var("flags")])),
                ]),
        )
        .method(
            method("hasHooks")
                .returns(TypeExpr::Bool)
                .body(vec![
                    s_return(e_binop(e_binop(e_method_call(e_this(), "__elephc_hook", vec![e_str("get")]), BinOp::StrictNotEq, e_null()), BinOp::Or, e_binop(e_method_call(e_this(), "__elephc_hook", vec![e_str("set")]), BinOp::StrictNotEq, e_null()))),
                ]),
        )
        .method(
            method("getHooks")
                .returns(t_array())
                .body(vec![
                    s_assign("out", e_array(vec![])),
                    s_foreach(e_array(vec![e_str("get"), e_str("set")]), None, "kind", vec![
                        s_assign("hook", e_method_call(e_this(), "__elephc_hook", vec![e_var("kind")])),
                        s_if(
                            e_binop(e_var("hook"), BinOp::StrictNotEq, e_null()),
                            vec![
                                s_array_assign("out", e_var("kind"), e_var("hook")),
                            ],
                            vec![],
                            None,
                        ),
                    ]),
                    s_return(e_var("out")),
                ]),
        )
        .method(
            method("__elephc_hook")
                .protected()
                .param("kind", TypeExpr::Str)
                .returns(t_nullable(t_class("ReflectionMethod")))
                .body(vec![
                    s_assign("class", e_this_prop("__c")),
                    s_assign("property", e_this_prop("__p")),
                    s_assign("backed", e_bool(false)),
                    s_while(e_not(e_call("isset", vec![e_index(e_var("property"), e_var("kind"))])), vec![
                        s_assign("flags", e_null_coalesce(e_index(e_var("property"), e_str("flags")), e_int(576))),
                        s_if(
                            e_binop(e_not(e_binop(e_var("flags"), BinOp::BitAnd, e_int(576))), BinOp::And, e_binop(e_binop(e_var("kind"), BinOp::StrictEq, e_str("get")), BinOp::Or, e_not(e_binop(e_var("flags"), BinOp::BitAnd, e_int(128))))),
                            vec![
                                s_assign("backed", e_bool(true)),
                            ],
                            vec![],
                            None,
                        ),
                        s_if(
                            e_binop(e_binop(e_var("property"), BinOp::StrictEq, e_null()), BinOp::Or, e_not(e_call("isset", vec![e_index(e_var("class"), e_str("parent"))]))),
                            vec![
                                s_return(e_null()),
                            ],
                            vec![],
                            None,
                        ),
                        s_assign("class", e_call("__elephc_refl_class", vec![e_index(e_var("class"), e_str("parent"))])),
                        s_assign("property", e_null()),
                        s_foreach(e_null_coalesce(e_index(e_var("class"), e_str("p")), e_array(vec![])), None, "own", vec![
                            s_if(
                                e_binop(e_binop(e_index(e_var("own"), e_str("n")), BinOp::StrictEq, e_index(e_this_prop("__p"), e_str("n"))), BinOp::And, e_not(e_binop(e_index(e_var("own"), e_str("flags")), BinOp::BitAnd, e_int(4)))),
                                vec![
                                    s_assign("property", e_var("own")),
                                ],
                                vec![],
                                None,
                            ),
                        ]),
                        s_if(
                            e_binop(e_var("property"), BinOp::StrictEq, e_null()),
                            vec![
                                s_assign("property", e_array_assoc(vec![(e_str("n"), e_index(e_this_prop("__p"), e_str("n")))])),
                            ],
                            vec![],
                            None,
                        ),
                    ]),
                    s_assign("at", e_index(e_var("property"), e_var("kind"))),
                    s_if(
                        e_binop(e_var("backed"), BinOp::And, e_call("is_array", vec![e_var("at")])),
                        vec![
                            s_return(e_null()),
                        ],
                        vec![],
                        None,
                    ),
                    s_assign("m", e_call("__elephc_refl_op_alloc", vec![e_str("ReflectionMethod")])),
                    s_if(
                        e_call("is_array", vec![e_var("at")]),
                        vec![
                            s_expr(e_method_call(e_var("m"), "__elephc_abstract", vec![e_var("class"), e_var("at")])),
                        ],
                        vec![],
                        Some(vec![
                        s_expr(e_method_call(e_var("m"), "__elephc_bind", vec![e_array(vec![e_index(e_var("class"), e_str("n")), e_var("at")])])),
                    ]),
                    ),
                    s_return(e_var("m")),
                ]),
        )
        .method(
            method("hasHook")
                .param("type", t_class("PropertyHookType"))
                .returns(TypeExpr::Bool)
                .body(vec![
                    s_return(e_binop(e_method_call(e_this(), "__elephc_hook", vec![e_prop(e_var("type"), "value")]), BinOp::StrictNotEq, e_null())),
                ]),
        )
        .method(
            method("getHook")
                .param("type", t_class("PropertyHookType"))
                .returns(t_nullable(t_class("ReflectionMethod")))
                .body(vec![
                    s_return(e_method_call(e_this(), "__elephc_hook", vec![e_prop(e_var("type"), "value")])),
                ]),
        )
        .build()
}

/// `__elephc_refl_read_dynamic` — transcribed from the PHP form.
fn decl_fn_elephc_refl_read_dynamic() -> Stmt {
    function("__elephc_refl_read_dynamic")
        .param("object", t_class("object"))
        .param("name", TypeExpr::Str)
        .returns(t_mixed())
        .body(vec![
            s_if(
                e_binop(e_not(e_call("__elephc_refl_has_dynamic", vec![e_var("object"), e_var("name")])), BinOp::And, e_not(e_call("isset", vec![e_index(e_call("__elephc_refl_methods", vec![e_call("__elephc_refl_class", vec![e_call("get_class", vec![e_var("object")])])]), e_str("__get"))]))),
                vec![
                    s_expr(e_call("__elephc_builtin_warning", vec![e_binop(e_binop(e_binop(e_str("Undefined property: "), BinOp::Concat, e_call("get_class", vec![e_var("object")])), BinOp::Concat, e_str("::$")), BinOp::Concat, e_var("name"))])),
                    s_return(e_null()),
                ],
                vec![],
                None,
            ),
            s_return(e_dyn_prop(e_var("object"), e_var("name"))),
        ])
        .build()
}

/// `__elephc_refl_has_dynamic` — transcribed from the PHP form.
fn decl_fn_elephc_refl_has_dynamic() -> Stmt {
    function("__elephc_refl_has_dynamic")
        .param("object", t_class("object"))
        .param("name", TypeExpr::Str)
        .returns(TypeExpr::Bool)
        .body(vec![
            s_return(e_call("array_key_exists", vec![e_var("name"), e_call("__elephc_refl_dynamic", vec![e_var("object")])])),
        ])
        .build()
}

/// `__elephc_refl_property_exists` — transcribed from the PHP form.
fn decl_fn_elephc_refl_property_exists() -> Stmt {
    function("__elephc_refl_property_exists")
        .param("object_or_class", t_mixed())
        .param("property", TypeExpr::Str)
        .returns(TypeExpr::Bool)
        .body(vec![
            s_if(
                e_binop(e_not(e_call("is_object", vec![e_var("object_or_class")])), BinOp::And, e_not(e_call("is_string", vec![e_var("object_or_class")]))),
                vec![
                    s_throw(e_new("TypeError", vec![e_binop(e_binop(e_str("property_exists(): Argument #1 ($object_or_class) must be of type object|string, "), BinOp::Concat, e_call("get_debug_type", vec![e_var("object_or_class")])), BinOp::Concat, e_str(" given"))])),
                ],
                vec![],
                None,
            ),
            s_assign("class", e_call("__elephc_refl_class", vec![e_ternary(e_call("is_object", vec![e_var("object_or_class")]), e_call("get_class", vec![e_var("object_or_class")]), e_var("object_or_class"))])),
            s_if(
                e_binop(e_var("class"), BinOp::StrictNotEq, e_null()),
                vec![
                    s_assign("entry", e_null_coalesce(e_index(e_call("__elephc_refl_properties", vec![e_var("class")]), e_var("property")), e_null())),
                    s_if(
                        e_binop(e_binop(e_var("entry"), BinOp::StrictNotEq, e_null()), BinOp::And, e_binop(e_binop(e_index(e_var("entry"), e_int(0)), BinOp::StrictEq, e_index(e_var("class"), e_str("n"))), BinOp::Or, e_not(e_binop(e_index(e_index(e_index(e_call("__elephc_refl_class", vec![e_index(e_var("entry"), e_int(0))]), e_str("p")), e_index(e_var("entry"), e_int(1))), e_str("flags")), BinOp::BitAnd, e_int(4))))),
                        vec![
                            s_return(e_bool(true)),
                        ],
                        vec![],
                        None,
                    ),
                ],
                vec![],
                None,
            ),
            s_return(e_binop(e_call("is_object", vec![e_var("object_or_class")]), BinOp::And, e_call("__elephc_refl_has_dynamic", vec![e_var("object_or_class"), e_var("property")]))),
        ])
        .build()
}

/// `__elephc_refl_dynamic` — transcribed from the PHP form.
fn decl_fn_elephc_refl_dynamic() -> Stmt {
    function("__elephc_refl_dynamic")
        .param("object", t_class("object"))
        .param_default("undeclared", TypeExpr::Bool, e_bool(false))
        .returns(t_array())
        .body(vec![
            s_assign("class", e_call("__elephc_refl_class", vec![e_call("get_class", vec![e_var("object")])])),
            s_assign("declared", e_ternary(e_binop(e_var("class"), BinOp::StrictEq, e_null()), e_array(vec![]), e_call("__elephc_refl_properties", vec![e_var("class")]))),
            s_assign("out", e_array(vec![])),
            s_foreach(e_cast(CastType::Array, e_var("object")), Some("key"), "value", vec![
                s_assign("key", e_cast(CastType::String, e_var("key"))),
                s_if(
                    e_binop(e_binop(e_var("key"), BinOp::StrictNotEq, e_str("")), BinOp::And, e_binop(e_index(e_var("key"), e_int(0)), BinOp::StrictEq, e_str("\0"))),
                    vec![
                        s_continue(1),
                    ],
                    vec![],
                    None,
                ),
                s_if(
                    e_call("isset", vec![e_index(e_var("declared"), e_var("key"))]),
                    vec![
                        s_if(
                            e_var("undeclared"),
                            vec![
                                s_continue(1),
                            ],
                            vec![],
                            None,
                        ),
                        s_assign("entry", e_index(e_var("declared"), e_var("key"))),
                        s_if(
                            e_binop(e_not(e_binop(e_index(e_index(e_index(e_call("__elephc_refl_class", vec![e_index(e_var("entry"), e_int(0))]), e_str("p")), e_index(e_var("entry"), e_int(1))), e_str("flags")), BinOp::BitAnd, e_int(4))), BinOp::Or, e_binop(e_index(e_var("entry"), e_int(0)), BinOp::StrictEq, e_index(e_var("class"), e_str("n")))),
                            vec![
                                s_continue(1),
                            ],
                            vec![],
                            None,
                        ),
                    ],
                    vec![],
                    None,
                ),
                s_array_assign("out", e_var("key"), e_var("value")),
            ]),
            s_return(e_var("out")),
        ])
        .build()
}

/// `bootstrap 1` — transcribed from the PHP form.
fn decl_stmt_bootstrap_1() -> Stmt {
    Stmt::new(StmtKind::EnumDecl { name: "PropertyHookType".to_string(), generics: None, backing_type: Some(TypeExpr::Str), cases: vec![EnumCaseDecl { name: "Get".to_string(), value: Some(e_str("get")), span: Span::dummy(), attributes: Vec::new() }, EnumCaseDecl { name: "Set".to_string(), value: Some(e_str("set")), span: Span::dummy(), attributes: Vec::new() }], implements: Vec::new(), trait_uses: Vec::new(), methods: Vec::new(), constants: Vec::new() }, Span::dummy())
}

/// `__elephc_refl_constant_value` — transcribed from the PHP form.
fn decl_fn_elephc_refl_constant_value() -> Stmt {
    function("__elephc_refl_constant_value")
        .param("class", TypeExpr::Str)
        .param("name", TypeExpr::Str)
        .param("c", t_mixed())
        .returns(t_mixed())
        .body(vec![
            s_assign("v", e_call("__elephc_refl_x_value", vec![e_index(e_var("c"), e_str("v"))])),
            s_if(
                e_binop(e_not(e_call("is_object", vec![e_var("v")])), BinOp::Or, e_not(e_call("isset", vec![e_index(e_var("c"), e_str("t"))]))),
                vec![
                    s_return(e_var("v")),
                ],
                vec![],
                None,
            ),
            s_foreach(e_call("__elephc_refl_type_members", vec![e_call("ltrim", vec![e_index(e_var("c"), e_str("t")), e_str("?")])]), None, "member", vec![
                s_if(
                    e_binop(e_binop(e_binop(e_binop(e_var("member"), BinOp::StrictEq, e_str("mixed")), BinOp::Or, e_binop(e_var("member"), BinOp::StrictEq, e_str("object"))), BinOp::Or, e_binop(e_var("member"), BinOp::StrictEq, e_str("self"))), BinOp::Or, e_binop(e_var("member"), BinOp::StrictEq, e_str("static"))),
                    vec![
                        s_return(e_var("v")),
                    ],
                    vec![],
                    None,
                ),
                s_assign("all", e_bool(true)),
                s_foreach(e_call("explode", vec![e_str("&"), e_var("member")]), None, "part", vec![
                    s_if(
                        e_not(e_call("is_a", vec![e_var("v"), e_var("part")])),
                        vec![
                            s_assign("all", e_bool(false)),
                        ],
                        vec![],
                        None,
                    ),
                ]),
                s_if(
                    e_var("all"),
                    vec![
                        s_return(e_var("v")),
                    ],
                    vec![],
                    None,
                ),
            ]),
            s_throw(e_new("TypeError", vec![e_binop(e_binop(e_binop(e_binop(e_binop(e_binop(e_binop(e_str("Cannot assign "), BinOp::Concat, e_call("get_class", vec![e_var("v")])), BinOp::Concat, e_str(" to class constant ")), BinOp::Concat, e_var("class")), BinOp::Concat, e_str("::")), BinOp::Concat, e_var("name")), BinOp::Concat, e_str(" of type ")), BinOp::Concat, e_index(e_var("c"), e_str("t")))])),
        ])
        .build()
}

/// `__elephc_refl_constant_text` — transcribed from the PHP form.
fn decl_fn_elephc_refl_constant_text() -> Stmt {
    function("__elephc_refl_constant_text")
        .param("class", TypeExpr::Str)
        .param("name", TypeExpr::Str)
        .param("c", t_mixed())
        .param("indent", TypeExpr::Str)
        .returns(TypeExpr::Str)
        .body(vec![
            s_assign("v", e_call("__elephc_refl_constant_value", vec![e_var("class"), e_var("name"), e_var("c")])),
            s_assign("out", e_binop(e_binop(e_call("__elephc_refl_indent_doc", vec![e_var("c"), e_var("indent")]), BinOp::Concat, e_var("indent")), BinOp::Concat, e_str("Constant [ "))),
            s_if(
                e_binop(e_index(e_var("c"), e_str("flags")), BinOp::BitAnd, e_int(32)),
                vec![
                    s_assign("out", e_binop(e_var("out"), BinOp::Concat, e_str("final "))),
                ],
                vec![],
                None,
            ),
            s_assign("out", e_binop(e_var("out"), BinOp::Concat, e_binop(e_call("__elephc_refl_visibility", vec![e_index(e_var("c"), e_str("flags"))]), BinOp::Concat, e_str(" ")))),
            s_if(
                e_call("isset", vec![e_index(e_var("c"), e_str("t"))]),
                vec![
                    s_assign("out", e_binop(e_var("out"), BinOp::Concat, e_call("__elephc_refl_dump_type", vec![e_index(e_var("c"), e_str("t"))]))),
                ],
                vec![],
                Some(vec![
                s_assign("out", e_binop(e_var("out"), BinOp::Concat, e_ternary(e_call("is_object", vec![e_var("v")]), e_call("get_class", vec![e_var("v")]), e_call("__elephc_refl_type_name", vec![e_var("v")])))),
            ]),
            ),
            s_return(e_binop(e_binop(e_binop(e_binop(e_binop(e_var("out"), BinOp::Concat, e_str(" ")), BinOp::Concat, e_var("name")), BinOp::Concat, e_str(" ] { ")), BinOp::Concat, e_call("__elephc_refl_text", vec![e_var("v")])), BinOp::Concat, e_str(" }\n"))),
        ])
        .build()
}

/// `__elephc_refl_case_text` — transcribed from the PHP form.
fn decl_fn_elephc_refl_case_text() -> Stmt {
    function("__elephc_refl_case_text")
        .param("class", t_mixed())
        .param("name", TypeExpr::Str)
        .param("c", t_mixed())
        .param("indent", TypeExpr::Str)
        .returns(TypeExpr::Str)
        .body(vec![
            s_assign("out", e_binop(e_binop(e_binop(e_call("__elephc_refl_indent_doc", vec![e_var("c"), e_var("indent")]), BinOp::Concat, e_var("indent")), BinOp::Concat, e_str("Case ")), BinOp::Concat, e_var("name"))),
            s_if(
                e_call("isset", vec![e_index(e_var("class"), e_str("back"))]),
                vec![
                    s_assign("case", e_call("__elephc_refl_x_value", vec![e_index(e_var("c"), e_str("v"))])),
                    s_assign("out", e_binop(e_var("out"), BinOp::Concat, e_binop(e_str(" = "), BinOp::Concat, e_prop(e_var("case"), "value")))),
                ],
                vec![],
                None,
            ),
            s_return(e_binop(e_var("out"), BinOp::Concat, e_str("\n"))),
        ])
        .build()
}

/// `ReflectionClassConstant` — transcribed from the PHP form.
fn decl_class_reflectionclassconstant() -> Stmt {
    class("ReflectionClassConstant")
        .implements("Stringable")
        .implements("Reflector")
        .constant("IS_PUBLIC", e_int(1))
        .constant_type(TypeExpr::Int)
        .constant("IS_PROTECTED", e_int(2))
        .constant_type(TypeExpr::Int)
        .constant("IS_PRIVATE", e_int(4))
        .constant_type(TypeExpr::Int)
        .constant("IS_FINAL", e_int(32))
        .constant_type(TypeExpr::Int)
        .prop("name", TypeExpr::Str, None)
        .prop("class", TypeExpr::Str, None)
        .protected_prop("__k", t_mixed(), None)
        .protected_prop("__c", t_mixed(), None)
        .method(
            method("__clone")
                .private()
                .returns(TypeExpr::Void),
        )
        .method(
            method("__construct")
                .param("class", t_mixed())
                .param_attr_with("__ElephcType", vec![e_str("object|string")])
                .param("constant", TypeExpr::Str)
                .body(vec![
                    s_assign("class", e_call("__elephc_refl_arg", vec![e_var("class"), e_str("object|string"), e_str("ReflectionClassConstant::__construct"), e_int(1), e_str("class")])),
                    s_assign("record", e_call("__elephc_refl_need_class", vec![e_call("__elephc_refl_class_of", vec![e_var("class")]), e_int(0)])),
                    s_assign("owner", e_null_coalesce(e_index(e_call("__elephc_refl_constants", vec![e_var("record")]), e_var("constant")), e_null())),
                    s_if(
                        e_binop(e_var("owner"), BinOp::StrictEq, e_null()),
                        vec![
                            s_throw(e_new("ReflectionException", vec![e_binop(e_binop(e_binop(e_binop(e_str("Constant "), BinOp::Concat, e_index(e_var("record"), e_str("n"))), BinOp::Concat, e_str("::")), BinOp::Concat, e_var("constant")), BinOp::Concat, e_str(" does not exist"))])),
                        ],
                        vec![],
                        None,
                    ),
                    s_prop_assign(e_this(), "__c", e_call("__elephc_refl_class", vec![e_var("owner")])),
                    s_prop_assign(e_this(), "__k", e_index(e_index(e_this_prop("__c"), e_str("c")), e_var("constant"))),
                    s_prop_assign(e_this(), "name", e_var("constant")),
                    s_prop_assign(e_this(), "class", e_index(e_this_prop("__c"), e_str("n"))),
                ]),
        )
        .method(
            method("__toString")
                .returns(TypeExpr::Str)
                .body(vec![
                    s_return(e_call("__elephc_refl_constant_text", vec![e_index(e_this_prop("__c"), e_str("n")), e_this_prop("name"), e_this_prop("__k"), e_str("")])),
                ]),
        )
        .method(
            method("getName")
                .returns(TypeExpr::Str)
                .body(vec![
                    s_return(e_this_prop("name")),
                ]),
        )
        .method(
            method("getValue")
                .returns(t_mixed())
                .body(vec![
                    s_return(e_call("__elephc_refl_constant_value", vec![e_index(e_this_prop("__c"), e_str("n")), e_this_prop("name"), e_this_prop("__k")])),
                ]),
        )
        .method(
            method("isPublic")
                .returns(TypeExpr::Bool)
                .body(vec![
                    s_return(e_binop(e_binop(e_index(e_this_prop("__k"), e_str("flags")), BinOp::BitAnd, e_int(1)), BinOp::StrictNotEq, e_int(0))),
                ]),
        )
        .method(
            method("isPrivate")
                .returns(TypeExpr::Bool)
                .body(vec![
                    s_return(e_binop(e_binop(e_index(e_this_prop("__k"), e_str("flags")), BinOp::BitAnd, e_int(4)), BinOp::StrictNotEq, e_int(0))),
                ]),
        )
        .method(
            method("isProtected")
                .returns(TypeExpr::Bool)
                .body(vec![
                    s_return(e_binop(e_binop(e_index(e_this_prop("__k"), e_str("flags")), BinOp::BitAnd, e_int(2)), BinOp::StrictNotEq, e_int(0))),
                ]),
        )
        .method(
            method("isFinal")
                .returns(TypeExpr::Bool)
                .body(vec![
                    s_return(e_binop(e_binop(e_index(e_this_prop("__k"), e_str("flags")), BinOp::BitAnd, e_int(32)), BinOp::StrictNotEq, e_int(0))),
                ]),
        )
        .method(
            method("getModifiers")
                .returns(TypeExpr::Int)
                .body(vec![
                    s_return(e_index(e_this_prop("__k"), e_str("flags"))),
                ]),
        )
        .method(
            method("getDeclaringClass")
                .returns(t_class("ReflectionClass"))
                .body(vec![
                    s_return(e_call("__elephc_refl_make_class", vec![e_index(e_this_prop("__c"), e_str("n"))])),
                ]),
        )
        .method(
            method("getDocComment")
                .returns(t_union(vec![TypeExpr::Str, TypeExpr::False]))
                .body(vec![
                    s_return(e_null_coalesce(e_index(e_this_prop("__k"), e_str("doc")), e_bool(false))),
                ]),
        )
        .method(
            method("getAttributes")
                .param_default("name", t_nullable(TypeExpr::Str), e_null())
                .param_default("flags", TypeExpr::Int, e_int(0))
                .returns(t_array())
                .body(vec![
                    s_return(e_call("__elephc_refl_attributes", vec![e_null_coalesce(e_index(e_this_prop("__k"), e_str("attr")), e_null()), e_int(16), e_var("name"), e_var("flags")])),
                ]),
        )
        .method(
            method("isEnumCase")
                .returns(TypeExpr::Bool)
                .body(vec![
                    s_return(e_call("isset", vec![e_index(e_this_prop("__k"), e_str("case"))])),
                ]),
        )
        .method(
            method("isDeprecated")
                .returns(TypeExpr::Bool)
                .body(vec![
                    s_return(e_call("isset", vec![e_index(e_this_prop("__k"), e_str("depr"))])),
                ]),
        )
        .method(
            method("hasType")
                .returns(TypeExpr::Bool)
                .body(vec![
                    s_return(e_call("isset", vec![e_index(e_this_prop("__k"), e_str("t"))])),
                ]),
        )
        .method(
            method("getType")
                .returns(t_nullable(t_class("ReflectionType")))
                .body(vec![
                    s_return(e_call("__elephc_refl_type", vec![e_null_coalesce(e_index(e_this_prop("__k"), e_str("t")), e_null())])),
                ]),
        )
        .build()
}

/// `ReflectionEnumUnitCase` — transcribed from the PHP form.
fn decl_class_reflectionenumunitcase() -> Stmt {
    class("ReflectionEnumUnitCase")
        .extends("ReflectionClassConstant")
        .method(
            method("__construct")
                .param("class", t_mixed())
                .param_attr_with("__ElephcType", vec![e_str("object|string")])
                .param("constant", TypeExpr::Str)
                .body(vec![
                    s_assign("class", e_call("__elephc_refl_arg", vec![e_var("class"), e_str("object|string"), e_str("ReflectionEnumUnitCase::__construct"), e_int(1), e_str("class")])),
                    s_expr(e_parent_call("__construct", vec![e_var("class"), e_var("constant")])),
                    s_if(
                        e_not(e_call("isset", vec![e_index(e_this_prop("__k"), e_str("case"))])),
                        vec![
                            s_throw(e_new("ReflectionException", vec![e_binop(e_binop(e_binop(e_binop(e_str("Constant "), BinOp::Concat, e_index(e_this_prop("__c"), e_str("n"))), BinOp::Concat, e_str("::")), BinOp::Concat, e_var("constant")), BinOp::Concat, e_str(" is not a case"))])),
                        ],
                        vec![],
                        None,
                    ),
                ]),
        )
        .method(
            method("getEnum")
                .returns(t_class("ReflectionEnum"))
                .body(vec![
                    s_return(e_new("ReflectionEnum", vec![e_index(e_this_prop("__c"), e_str("n"))])),
                ]),
        )
        .method(
            method("getValue")
                .returns(t_class("UnitEnum"))
                .body(vec![
                    s_return(e_call("__elephc_refl_x_value", vec![e_index(e_this_prop("__k"), e_str("v"))])),
                ]),
        )
        .build()
}

/// `ReflectionEnumBackedCase` — transcribed from the PHP form.
fn decl_class_reflectionenumbackedcase() -> Stmt {
    class("ReflectionEnumBackedCase")
        .extends("ReflectionEnumUnitCase")
        .method(
            method("__construct")
                .param("class", t_mixed())
                .param_attr_with("__ElephcType", vec![e_str("object|string")])
                .param("constant", TypeExpr::Str)
                .body(vec![
                    s_assign("class", e_call("__elephc_refl_arg", vec![e_var("class"), e_str("object|string"), e_str("ReflectionEnumBackedCase::__construct"), e_int(1), e_str("class")])),
                    s_expr(e_parent_call("__construct", vec![e_var("class"), e_var("constant")])),
                    s_if(
                        e_not(e_call("isset", vec![e_index(e_this_prop("__c"), e_str("back"))])),
                        vec![
                            s_throw(e_new("ReflectionException", vec![e_binop(e_binop(e_binop(e_binop(e_str("Enum case "), BinOp::Concat, e_index(e_this_prop("__c"), e_str("n"))), BinOp::Concat, e_str("::")), BinOp::Concat, e_var("constant")), BinOp::Concat, e_str(" is not a backed case"))])),
                        ],
                        vec![],
                        None,
                    ),
                ]),
        )
        .method(
            method("getBackingValue")
                .returns(t_union(vec![TypeExpr::Int, TypeExpr::Str]))
                .body(vec![
                    s_return(e_prop(e_method_call(e_this(), "getValue", vec![]), "value")),
                ]),
        )
        .build()
}

/// `__elephc_refl_no_lazy` — transcribed from the PHP form.
fn decl_fn_elephc_refl_no_lazy() -> Stmt {
    function("__elephc_refl_no_lazy")
        .returns(t_class("Error"))
        .body(vec![
            s_return(e_new("Error", vec![e_str("Lazy objects are not supported")])),
        ])
        .build()
}

/// `ReflectionClass` — transcribed from the PHP form.
fn decl_class_reflectionclass() -> Stmt {
    class("ReflectionClass")
        .implements("Stringable")
        .implements("Reflector")
        .constant("IS_IMPLICIT_ABSTRACT", e_int(16))
        .constant_type(TypeExpr::Int)
        .constant("IS_EXPLICIT_ABSTRACT", e_int(64))
        .constant_type(TypeExpr::Int)
        .constant("IS_FINAL", e_int(32))
        .constant_type(TypeExpr::Int)
        .constant("IS_READONLY", e_int(65536))
        .constant_type(TypeExpr::Int)
        .constant("SKIP_INITIALIZATION_ON_SERIALIZE", e_int(8))
        .constant_type(TypeExpr::Int)
        .constant("SKIP_DESTRUCTOR", e_int(16))
        .constant_type(TypeExpr::Int)
        .prop("name", TypeExpr::Str, None)
        .protected_prop("__c", t_mixed(), None)
        .protected_prop("__o", t_mixed(), Some(e_null()))
        .method(
            method("__clone")
                .private()
                .returns(TypeExpr::Void),
        )
        .method(
            method("__construct")
                .param("objectOrClass", t_mixed())
                .param_attr_with("__ElephcType", vec![e_str("object|string")])
                .body(vec![
                    s_assign("objectOrClass", e_call("__elephc_refl_arg", vec![e_var("objectOrClass"), e_str("object|string"), e_str("ReflectionClass::__construct"), e_int(1), e_str("objectOrClass")])),
                    s_prop_assign(e_this(), "__c", e_call("__elephc_refl_need_class", vec![e_call("__elephc_refl_class_of", vec![e_var("objectOrClass")]), e_neg(e_int(1))])),
                    s_prop_assign(e_this(), "name", e_index(e_this_prop("__c"), e_str("n"))),
                ]),
        )
        .method(
            method("__elephc_record")
                .returns(t_mixed())
                .body(vec![
                    s_return(e_this_prop("__c")),
                ]),
        )
        .method(
            method("__toString")
                .returns(TypeExpr::Str)
                .body(vec![
                    s_return(e_method_call(e_this(), "__elephc_text", vec![e_str("")])),
                ]),
        )
        .method(
            method("__elephc_text")
                .protected()
                .param("indent", TypeExpr::Str)
                .returns(TypeExpr::Str)
                .body(vec![
                    s_assign("c", e_this_prop("__c")),
                    s_assign("kinds", e_array_assoc(vec![(e_str("c"), e_str("Class")), (e_str("i"), e_str("Interface")), (e_str("t"), e_str("Trait")), (e_str("e"), e_str("Enum"))])),
                    s_assign("out", e_call("__elephc_refl_indent_doc", vec![e_var("c"), e_var("indent")])),
                    s_assign("out", e_binop(e_var("out"), BinOp::Concat, e_ternary(e_binop(e_this_prop("__o"), BinOp::StrictNotEq, e_null()), e_binop(e_var("indent"), BinOp::Concat, e_str("Object of class [ ")), e_binop(e_binop(e_var("indent"), BinOp::Concat, e_index(e_var("kinds"), e_index(e_var("c"), e_str("kind")))), BinOp::Concat, e_str(" [ "))))),
                    s_assign("out", e_binop(e_var("out"), BinOp::Concat, e_ternary(e_call("isset", vec![e_index(e_var("c"), e_str("int"))]), e_binop(e_binop(e_str("<internal"), BinOp::Concat, e_ternary(e_call("isset", vec![e_index(e_var("c"), e_str("ext"))]), e_binop(e_str(":"), BinOp::Concat, e_index(e_var("c"), e_str("ext"))), e_str(""))), BinOp::Concat, e_str("> ")), e_str("<user> ")))),
                    s_if(
                        e_binop(e_call("__elephc_refl_is_hooked", vec![e_var("c")]), BinOp::Or, e_binop(e_binop(e_binop(e_index(e_var("c"), e_str("kind")), BinOp::StrictNotEq, e_str("i")), BinOp::And, e_binop(e_index(e_var("c"), e_str("kind")), BinOp::StrictNotEq, e_str("t"))), BinOp::And, e_call("__elephc_refl_is_a", vec![e_var("c"), e_str("Traversable")]))),
                        vec![
                            s_assign("out", e_binop(e_var("out"), BinOp::Concat, e_str("<iterateable> "))),
                        ],
                        vec![],
                        None,
                    ),
                    s_if(
                        e_binop(e_index(e_var("c"), e_str("kind")), BinOp::StrictEq, e_str("i")),
                        vec![
                            s_assign("out", e_binop(e_var("out"), BinOp::Concat, e_str("interface "))),
                        ],
                        vec![
                        (e_binop(e_index(e_var("c"), e_str("kind")), BinOp::StrictEq, e_str("t")), vec![
                            s_assign("out", e_binop(e_var("out"), BinOp::Concat, e_str("trait "))),
                        ]),
                        (e_binop(e_index(e_var("c"), e_str("kind")), BinOp::StrictEq, e_str("e")), vec![
                            s_assign("out", e_binop(e_var("out"), BinOp::Concat, e_str("enum "))),
                        ]),
                    ],
                        Some(vec![
                        s_if(
                            e_method_call(e_this(), "isAbstract", vec![]),
                            vec![
                                s_assign("out", e_binop(e_var("out"), BinOp::Concat, e_str("abstract "))),
                            ],
                            vec![],
                            None,
                        ),
                        s_if(
                            e_null_coalesce(e_index(e_var("c"), e_str("flags")), e_int(0)),
                            vec![
                                s_if(
                                    e_binop(e_index(e_var("c"), e_str("flags")), BinOp::BitAnd, e_int(32)),
                                    vec![
                                        s_assign("out", e_binop(e_var("out"), BinOp::Concat, e_str("final "))),
                                    ],
                                    vec![],
                                    None,
                                ),
                                s_if(
                                    e_binop(e_index(e_var("c"), e_str("flags")), BinOp::BitAnd, e_int(65536)),
                                    vec![
                                        s_assign("out", e_binop(e_var("out"), BinOp::Concat, e_str("readonly "))),
                                    ],
                                    vec![],
                                    None,
                                ),
                            ],
                            vec![],
                            None,
                        ),
                        s_assign("out", e_binop(e_var("out"), BinOp::Concat, e_str("class "))),
                    ]),
                    ),
                    s_assign("out", e_binop(e_var("out"), BinOp::Concat, e_index(e_var("c"), e_str("n")))),
                    s_if(
                        e_call("isset", vec![e_index(e_var("c"), e_str("parent"))]),
                        vec![
                            s_assign("out", e_binop(e_var("out"), BinOp::Concat, e_binop(e_str(" extends "), BinOp::Concat, e_method_call(e_this(), "__elephc_parent_name", vec![])))),
                        ],
                        vec![],
                        None,
                    ),
                    s_if(
                        e_call("isset", vec![e_index(e_var("c"), e_str("back"))]),
                        vec![
                            s_assign("out", e_binop(e_var("out"), BinOp::Concat, e_binop(e_str(": "), BinOp::Concat, e_index(e_var("c"), e_str("back"))))),
                        ],
                        vec![],
                        None,
                    ),
                    s_assign("interfaces", e_call("__elephc_refl_interfaces", vec![e_var("c")])),
                    s_if(
                        e_binop(e_var("interfaces"), BinOp::StrictNotEq, e_array(vec![])),
                        vec![
                            s_assign("out", e_binop(e_var("out"), BinOp::Concat, e_binop(e_ternary(e_binop(e_index(e_var("c"), e_str("kind")), BinOp::StrictEq, e_str("i")), e_str(" extends "), e_str(" implements ")), BinOp::Concat, e_call("implode", vec![e_str(", "), e_var("interfaces")])))),
                        ],
                        vec![],
                        None,
                    ),
                    s_assign("out", e_binop(e_var("out"), BinOp::Concat, e_str(" ] {\n"))),
                    s_if(
                        e_not(e_call("isset", vec![e_index(e_var("c"), e_str("int"))])),
                        vec![
                            s_assign("out", e_binop(e_var("out"), BinOp::Concat, e_binop(e_binop(e_binop(e_binop(e_binop(e_binop(e_binop(e_var("indent"), BinOp::Concat, e_str("  @@ ")), BinOp::Concat, e_call("__elephc_refl_file", vec![e_var("c")])), BinOp::Concat, e_str(" ")), BinOp::Concat, e_index(e_var("c"), e_str("from"))), BinOp::Concat, e_str("-")), BinOp::Concat, e_index(e_var("c"), e_str("to"))), BinOp::Concat, e_str("\n")))),
                        ],
                        vec![],
                        None,
                    ),
                    s_assign("sub", e_binop(e_var("indent"), BinOp::Concat, e_str("    "))),
                    s_assign("constants", e_str("")),
                    s_assign("cases", e_str("")),
                    s_assign("nconst", e_int(0)),
                    s_assign("ncase", e_int(0)),
                    s_foreach(e_call("__elephc_refl_constants", vec![e_var("c")]), Some("name"), "owner", vec![
                        s_assign("k", e_index(e_index(e_call("__elephc_refl_class", vec![e_var("owner")]), e_str("c")), e_var("name"))),
                        s_if(
                            e_call("isset", vec![e_index(e_var("k"), e_str("case"))]),
                            vec![
                                s_assign("cases", e_binop(e_var("cases"), BinOp::Concat, e_call("__elephc_refl_case_text", vec![e_var("c"), e_var("name"), e_var("k"), e_var("sub")]))),
                                s_expr(e_post_inc("ncase")),
                            ],
                            vec![],
                            Some(vec![
                            s_assign("constants", e_binop(e_var("constants"), BinOp::Concat, e_call("__elephc_refl_constant_text", vec![e_var("owner"), e_var("name"), e_var("k"), e_var("sub")]))),
                            s_expr(e_post_inc("nconst")),
                        ]),
                        ),
                    ]),
                    s_if(
                        e_binop(e_var("ncase"), BinOp::Gt, e_int(0)),
                        vec![
                            s_assign("out", e_binop(e_var("out"), BinOp::Concat, e_binop(e_binop(e_binop(e_binop(e_binop(e_binop(e_binop(e_str("\n"), BinOp::Concat, e_var("indent")), BinOp::Concat, e_str("  - Enum cases [")), BinOp::Concat, e_var("ncase")), BinOp::Concat, e_str("] {\n")), BinOp::Concat, e_var("cases")), BinOp::Concat, e_var("indent")), BinOp::Concat, e_str("  }\n")))),
                        ],
                        vec![],
                        None,
                    ),
                    s_assign("out", e_binop(e_var("out"), BinOp::Concat, e_binop(e_binop(e_binop(e_binop(e_binop(e_binop(e_binop(e_str("\n"), BinOp::Concat, e_var("indent")), BinOp::Concat, e_str("  - Constants [")), BinOp::Concat, e_var("nconst")), BinOp::Concat, e_str("] {\n")), BinOp::Concat, e_var("constants")), BinOp::Concat, e_var("indent")), BinOp::Concat, e_str("  }\n")))),
                    s_assign("static", e_str("")),
                    s_assign("instance", e_str("")),
                    s_assign("nstatic", e_int(0)),
                    s_assign("ninstance", e_int(0)),
                    s_foreach(e_call("__elephc_refl_properties", vec![e_var("c")]), None, "entry", vec![
                        s_assign("owner", e_call("__elephc_refl_class", vec![e_index(e_var("entry"), e_int(0))])),
                        s_assign("p", e_index(e_index(e_var("owner"), e_str("p")), e_index(e_var("entry"), e_int(1)))),
                        s_if(
                            e_binop(e_binop(e_index(e_var("p"), e_str("flags")), BinOp::BitAnd, e_int(4)), BinOp::And, e_binop(e_index(e_var("owner"), e_str("n")), BinOp::StrictNotEq, e_index(e_var("c"), e_str("n")))),
                            vec![
                                s_continue(1),
                            ],
                            vec![],
                            None,
                        ),
                        s_assign("text", e_call("__elephc_refl_property_text", vec![e_var("owner"), e_var("p"), e_var("sub")])),
                        s_if(
                            e_binop(e_index(e_var("p"), e_str("flags")), BinOp::BitAnd, e_int(16)),
                            vec![
                                s_assign("static", e_binop(e_var("static"), BinOp::Concat, e_var("text"))),
                                s_expr(e_post_inc("nstatic")),
                            ],
                            vec![],
                            Some(vec![
                            s_assign("instance", e_binop(e_var("instance"), BinOp::Concat, e_var("text"))),
                            s_expr(e_post_inc("ninstance")),
                        ]),
                        ),
                    ]),
                    s_assign("smethods", e_str("")),
                    s_assign("methods", e_str("")),
                    s_assign("nsmethod", e_int(0)),
                    s_assign("nmethod", e_int(0)),
                    s_foreach(e_call("__elephc_refl_methods", vec![e_var("c")]), None, "entry", vec![
                        s_assign("owner", e_call("__elephc_refl_class", vec![e_index(e_var("entry"), e_int(0))])),
                        s_assign("m", e_index(e_index(e_var("owner"), e_str("m")), e_index(e_var("entry"), e_int(1)))),
                        s_if(
                            e_binop(e_binop(e_index(e_var("m"), e_str("flags")), BinOp::BitAnd, e_int(4)), BinOp::And, e_binop(e_index(e_var("owner"), e_str("n")), BinOp::StrictNotEq, e_index(e_var("c"), e_str("n")))),
                            vec![
                                s_continue(1),
                            ],
                            vec![],
                            None,
                        ),
                        s_if(
                            e_call("isset", vec![e_index(e_var("owner"), e_str("int"))]),
                            vec![
                                s_array_assign("m", e_str("int"), e_bool(true)),
                                s_if(
                                    e_call("isset", vec![e_index(e_var("owner"), e_str("ext"))]),
                                    vec![
                                        s_array_assign("m", e_str("ext"), e_index(e_var("owner"), e_str("ext"))),
                                    ],
                                    vec![],
                                    None,
                                ),
                            ],
                            vec![],
                            None,
                        ),
                        s_assign("text", e_binop(e_str("\n"), BinOp::Concat, e_call("__elephc_refl_function_text", vec![e_var("m"), e_var("owner"), e_var("c"), e_var("sub"), e_null()]))),
                        s_if(
                            e_binop(e_index(e_var("m"), e_str("flags")), BinOp::BitAnd, e_int(16)),
                            vec![
                                s_assign("smethods", e_binop(e_var("smethods"), BinOp::Concat, e_var("text"))),
                                s_expr(e_post_inc("nsmethod")),
                            ],
                            vec![],
                            Some(vec![
                            s_assign("methods", e_binop(e_var("methods"), BinOp::Concat, e_var("text"))),
                            s_expr(e_post_inc("nmethod")),
                        ]),
                        ),
                    ]),
                    s_assign("out", e_binop(e_var("out"), BinOp::Concat, e_binop(e_binop(e_binop(e_binop(e_binop(e_binop(e_binop(e_str("\n"), BinOp::Concat, e_var("indent")), BinOp::Concat, e_str("  - Static properties [")), BinOp::Concat, e_var("nstatic")), BinOp::Concat, e_str("] {\n")), BinOp::Concat, e_var("static")), BinOp::Concat, e_var("indent")), BinOp::Concat, e_str("  }\n")))),
                    s_assign("out", e_binop(e_var("out"), BinOp::Concat, e_binop(e_binop(e_binop(e_binop(e_binop(e_binop(e_binop(e_str("\n"), BinOp::Concat, e_var("indent")), BinOp::Concat, e_str("  - Static methods [")), BinOp::Concat, e_var("nsmethod")), BinOp::Concat, e_str("] {")), BinOp::Concat, e_ternary(e_binop(e_var("nsmethod"), BinOp::StrictEq, e_int(0)), e_str("\n"), e_var("smethods"))), BinOp::Concat, e_var("indent")), BinOp::Concat, e_str("  }\n")))),
                    s_assign("out", e_binop(e_var("out"), BinOp::Concat, e_binop(e_binop(e_binop(e_binop(e_binop(e_binop(e_binop(e_str("\n"), BinOp::Concat, e_var("indent")), BinOp::Concat, e_str("  - Properties [")), BinOp::Concat, e_var("ninstance")), BinOp::Concat, e_str("] {\n")), BinOp::Concat, e_var("instance")), BinOp::Concat, e_var("indent")), BinOp::Concat, e_str("  }\n")))),
                    s_if(
                        e_binop(e_this_prop("__o"), BinOp::StrictNotEq, e_null()),
                        vec![
                            s_assign("dynamic", e_call("__elephc_refl_dynamic", vec![e_this_prop("__o"), e_bool(true)])),
                            s_assign("out", e_binop(e_var("out"), BinOp::Concat, e_binop(e_binop(e_binop(e_binop(e_str("\n"), BinOp::Concat, e_var("indent")), BinOp::Concat, e_str("  - Dynamic properties [")), BinOp::Concat, e_call("count", vec![e_var("dynamic")])), BinOp::Concat, e_str("] {\n")))),
                            s_foreach(e_var("dynamic"), Some("name"), "value", vec![
                                s_assign("out", e_binop(e_var("out"), BinOp::Concat, e_binop(e_binop(e_binop(e_var("sub"), BinOp::Concat, e_str("Property [ <dynamic> public $")), BinOp::Concat, e_var("name")), BinOp::Concat, e_str(" ]\n")))),
                            ]),
                            s_assign("out", e_binop(e_var("out"), BinOp::Concat, e_binop(e_var("indent"), BinOp::Concat, e_str("  }\n")))),
                        ],
                        vec![],
                        None,
                    ),
                    s_assign("out", e_binop(e_var("out"), BinOp::Concat, e_binop(e_binop(e_binop(e_binop(e_binop(e_binop(e_binop(e_str("\n"), BinOp::Concat, e_var("indent")), BinOp::Concat, e_str("  - Methods [")), BinOp::Concat, e_var("nmethod")), BinOp::Concat, e_str("] {")), BinOp::Concat, e_ternary(e_binop(e_var("nmethod"), BinOp::StrictEq, e_int(0)), e_str("\n"), e_var("methods"))), BinOp::Concat, e_var("indent")), BinOp::Concat, e_str("  }\n")))),
                    s_return(e_binop(e_binop(e_var("out"), BinOp::Concat, e_var("indent")), BinOp::Concat, e_str("}\n"))),
                ]),
        )
        .method(
            method("getName")
                .returns(TypeExpr::Str)
                .body(vec![
                    s_return(e_index(e_this_prop("__c"), e_str("n"))),
                ]),
        )
        .method(
            method("isInternal")
                .returns(TypeExpr::Bool)
                .body(vec![
                    s_return(e_call("isset", vec![e_index(e_this_prop("__c"), e_str("int"))])),
                ]),
        )
        .method(
            method("isUserDefined")
                .returns(TypeExpr::Bool)
                .body(vec![
                    s_return(e_not(e_call("isset", vec![e_index(e_this_prop("__c"), e_str("int"))]))),
                ]),
        )
        .method(
            method("isAnonymous")
                .returns(TypeExpr::Bool)
                .body(vec![
                    s_return(e_call("isset", vec![e_index(e_this_prop("__c"), e_str("anon"))])),
                ]),
        )
        .method(
            method("isInstantiable")
                .returns(TypeExpr::Bool)
                .body(vec![
                    s_if(
                        e_binop(e_binop(e_index(e_this_prop("__c"), e_str("kind")), BinOp::StrictNotEq, e_str("c")), BinOp::Or, e_method_call(e_this(), "isAbstract", vec![])),
                        vec![
                            s_return(e_bool(false)),
                        ],
                        vec![],
                        None,
                    ),
                    s_assign("ctor", e_call("__elephc_refl_constructor", vec![e_this_prop("__c")])),
                    s_return(e_binop(e_binop(e_var("ctor"), BinOp::StrictEq, e_null()), BinOp::Or, e_binop(e_binop(e_index(e_var("ctor"), e_str("flags")), BinOp::BitAnd, e_int(1)), BinOp::StrictNotEq, e_int(0)))),
                ]),
        )
        .method(
            method("isCloneable")
                .returns(TypeExpr::Bool)
                .body(vec![
                    s_if(
                        e_binop(e_binop(e_index(e_this_prop("__c"), e_str("kind")), BinOp::StrictNotEq, e_str("c")), BinOp::Or, e_method_call(e_this(), "isAbstract", vec![])),
                        vec![
                            s_return(e_bool(false)),
                        ],
                        vec![],
                        None,
                    ),
                    s_if(
                        e_call("isset", vec![e_index(e_this_prop("__c"), e_str("noclone"))]),
                        vec![
                            s_return(e_bool(false)),
                        ],
                        vec![],
                        None,
                    ),
                    s_assign("entry", e_null_coalesce(e_index(e_call("__elephc_refl_methods", vec![e_this_prop("__c")]), e_str("__clone")), e_null())),
                    s_if(
                        e_binop(e_var("entry"), BinOp::StrictNotEq, e_null()),
                        vec![
                            s_return(e_binop(e_binop(e_index(e_index(e_index(e_call("__elephc_refl_class", vec![e_index(e_var("entry"), e_int(0))]), e_str("m")), e_index(e_var("entry"), e_int(1))), e_str("flags")), BinOp::BitAnd, e_int(1)), BinOp::StrictNotEq, e_int(0))),
                        ],
                        vec![],
                        None,
                    ),
                    s_return(e_bool(true)),
                ]),
        )
        .method(
            method("getFileName")
                .returns(t_union(vec![TypeExpr::Str, TypeExpr::False]))
                .body(vec![
                    s_return(e_call("__elephc_refl_file", vec![e_this_prop("__c")])),
                ]),
        )
        .method(
            method("getStartLine")
                .returns(t_union(vec![TypeExpr::Int, TypeExpr::False]))
                .body(vec![
                    s_return(e_null_coalesce(e_index(e_this_prop("__c"), e_str("from")), e_bool(false))),
                ]),
        )
        .method(
            method("getEndLine")
                .returns(t_union(vec![TypeExpr::Int, TypeExpr::False]))
                .body(vec![
                    s_return(e_null_coalesce(e_index(e_this_prop("__c"), e_str("to")), e_bool(false))),
                ]),
        )
        .method(
            method("getDocComment")
                .returns(t_union(vec![TypeExpr::Str, TypeExpr::False]))
                .body(vec![
                    s_return(e_null_coalesce(e_index(e_this_prop("__c"), e_str("doc")), e_bool(false))),
                ]),
        )
        .method(
            method("getConstructor")
                .returns(t_nullable(t_class("ReflectionMethod")))
                .body(vec![
                    s_return(e_ternary(e_call("isset", vec![e_index(e_call("__elephc_refl_methods", vec![e_this_prop("__c")]), e_str("__construct"))]), e_new("ReflectionMethod", vec![e_index(e_this_prop("__c"), e_str("n")), e_str("__construct")]), e_null())),
                ]),
        )
        .method(
            method("hasMethod")
                .param("name", TypeExpr::Str)
                .returns(TypeExpr::Bool)
                .body(vec![
                    s_return(e_binop(e_call("isset", vec![e_index(e_call("__elephc_refl_methods", vec![e_this_prop("__c")]), e_call("strtolower", vec![e_var("name")]))]), BinOp::Or, e_binop(e_binop(e_index(e_this_prop("__c"), e_str("n")), BinOp::StrictEq, e_str("Closure")), BinOp::And, e_binop(e_call("strtolower", vec![e_var("name")]), BinOp::StrictEq, e_str("__invoke"))))),
                ]),
        )
        .method(
            method("getMethod")
                .param("name", TypeExpr::Str)
                .returns(t_class("ReflectionMethod"))
                .body(vec![
                    s_if(
                        e_binop(e_binop(e_binop(e_this_prop("__o"), BinOp::StrictEq, e_null()), BinOp::And, e_binop(e_index(e_this_prop("__c"), e_str("n")), BinOp::StrictEq, e_str("Closure"))), BinOp::And, e_binop(e_call("strtolower", vec![e_var("name")]), BinOp::StrictEq, e_str("__invoke"))),
                        vec![
                            s_assign("method", e_call("__elephc_refl_op_alloc", vec![e_str("ReflectionMethod")])),
                            s_expr(e_method_call(e_var("method"), "__elephc_invoker", vec![e_null()])),
                            s_return(e_var("method")),
                        ],
                        vec![],
                        None,
                    ),
                    s_return(e_new("ReflectionMethod", vec![e_ternary(e_instance_of(e_this_prop("__o"), "Closure"), e_this_prop("__o"), e_index(e_this_prop("__c"), e_str("n"))), e_var("name")])),
                ]),
        )
        .method(
            method("getMethods")
                .param_default("filter", t_nullable(TypeExpr::Int), e_null())
                .returns(t_array())
                .body(vec![
                    s_assign("out", e_array(vec![])),
                    s_foreach(e_call("__elephc_refl_methods", vec![e_this_prop("__c")]), Some("key"), "entry", vec![
                        s_assign("flags", e_index(e_index(e_index(e_call("__elephc_refl_class", vec![e_index(e_var("entry"), e_int(0))]), e_str("m")), e_index(e_var("entry"), e_int(1))), e_str("flags"))),
                        s_if(
                            e_binop(e_binop(e_var("flags"), BinOp::BitAnd, e_int(4)), BinOp::And, e_binop(e_index(e_var("entry"), e_int(0)), BinOp::StrictNotEq, e_index(e_this_prop("__c"), e_str("n")))),
                            vec![
                                s_continue(1),
                            ],
                            vec![],
                            None,
                        ),
                        s_if(
                            e_binop(e_binop(e_var("filter"), BinOp::StrictNotEq, e_null()), BinOp::And, e_not(e_binop(e_var("flags"), BinOp::BitAnd, e_var("filter")))),
                            vec![
                                s_continue(1),
                            ],
                            vec![],
                            None,
                        ),
                        s_array_push("out", e_new("ReflectionMethod", vec![e_index(e_this_prop("__c"), e_str("n")), e_cast(CastType::String, e_var("key"))])),
                    ]),
                    s_if(
                        e_binop(e_binop(e_index(e_this_prop("__c"), e_str("n")), BinOp::StrictEq, e_str("Closure")), BinOp::And, e_binop(e_binop(e_var("filter"), BinOp::StrictEq, e_null()), BinOp::Or, e_binop(e_var("filter"), BinOp::BitAnd, e_int(1)))),
                        vec![
                            s_array_push("out", e_method_call(e_this(), "getMethod", vec![e_str("__invoke")])),
                        ],
                        vec![],
                        None,
                    ),
                    s_return(e_var("out")),
                ]),
        )
        .method(
            method("__elephc_property")
                .protected()
                .param("name", TypeExpr::Str)
                .returns(t_mixed())
                .body(vec![
                    s_assign("entry", e_null_coalesce(e_index(e_call("__elephc_refl_properties", vec![e_this_prop("__c")]), e_var("name")), e_null())),
                    s_if(
                        e_binop(e_var("entry"), BinOp::StrictEq, e_null()),
                        vec![
                            s_return(e_null()),
                        ],
                        vec![],
                        None,
                    ),
                    s_assign("p", e_index(e_index(e_call("__elephc_refl_class", vec![e_index(e_var("entry"), e_int(0))]), e_str("p")), e_index(e_var("entry"), e_int(1)))),
                    s_return(e_ternary(e_binop(e_binop(e_index(e_var("p"), e_str("flags")), BinOp::BitAnd, e_int(4)), BinOp::And, e_binop(e_index(e_var("entry"), e_int(0)), BinOp::StrictNotEq, e_index(e_this_prop("__c"), e_str("n")))), e_null(), e_var("p"))),
                ]),
        )
        .method(
            method("hasProperty")
                .param("name", TypeExpr::Str)
                .returns(TypeExpr::Bool)
                .body(vec![
                    s_if(
                        e_binop(e_method_call(e_this(), "__elephc_property", vec![e_var("name")]), BinOp::StrictNotEq, e_null()),
                        vec![
                            s_return(e_bool(true)),
                        ],
                        vec![],
                        None,
                    ),
                    s_return(e_binop(e_binop(e_this_prop("__o"), BinOp::StrictNotEq, e_null()), BinOp::And, e_call("__elephc_refl_has_dynamic", vec![e_this_prop("__o"), e_var("name")]))),
                ]),
        )
        .method(
            method("getProperty")
                .param("name", TypeExpr::Str)
                .returns(t_class("ReflectionProperty"))
                .body(vec![
                    s_if(
                        e_binop(e_method_call(e_this(), "__elephc_property", vec![e_var("name")]), BinOp::StrictNotEq, e_null()),
                        vec![
                            s_return(e_new("ReflectionProperty", vec![e_index(e_this_prop("__c"), e_str("n")), e_var("name")])),
                        ],
                        vec![],
                        None,
                    ),
                    s_if(
                        e_binop(e_binop(e_this_prop("__o"), BinOp::StrictNotEq, e_null()), BinOp::And, e_call("__elephc_refl_has_dynamic", vec![e_this_prop("__o"), e_var("name")])),
                        vec![
                            s_return(e_new("ReflectionProperty", vec![e_this_prop("__o"), e_var("name")])),
                        ],
                        vec![],
                        None,
                    ),
                    s_assign("at", e_call("strpos", vec![e_var("name"), e_str("::")])),
                    s_if(
                        e_binop(e_var("at"), BinOp::StrictNotEq, e_bool(false)),
                        vec![
                            s_assign("class", e_call("substr", vec![e_var("name"), e_int(0), e_var("at")])),
                            s_assign("prop", e_call("substr", vec![e_var("name"), e_binop(e_var("at"), BinOp::Add, e_int(2))])),
                            s_assign("record", e_call("__elephc_refl_need_class", vec![e_var("class"), e_neg(e_int(1))])),
                            s_if(
                                e_not(e_call("__elephc_refl_is_a", vec![e_this_prop("__c"), e_index(e_var("record"), e_str("n"))])),
                                vec![
                                    s_throw(e_new("ReflectionException", vec![e_binop(e_binop(e_binop(e_binop(e_binop(e_str("Fully qualified property name "), BinOp::Concat, e_index(e_var("record"), e_str("n"))), BinOp::Concat, e_str("::$")), BinOp::Concat, e_var("prop")), BinOp::Concat, e_str(" does not specify a base class of ")), BinOp::Concat, e_index(e_this_prop("__c"), e_str("n"))), e_neg(e_int(1))])),
                                ],
                                vec![],
                                None,
                            ),
                            s_return(e_new("ReflectionProperty", vec![e_index(e_var("record"), e_str("n")), e_var("prop")])),
                        ],
                        vec![],
                        None,
                    ),
                    s_throw(e_new("ReflectionException", vec![e_binop(e_binop(e_binop(e_binop(e_str("Property "), BinOp::Concat, e_index(e_this_prop("__c"), e_str("n"))), BinOp::Concat, e_str("::$")), BinOp::Concat, e_var("name")), BinOp::Concat, e_str(" does not exist"))])),
                ]),
        )
        .method(
            method("getProperties")
                .param_default("filter", t_nullable(TypeExpr::Int), e_null())
                .returns(t_array())
                .body(vec![
                    s_assign("out", e_array(vec![])),
                    s_foreach(e_call("__elephc_refl_properties", vec![e_this_prop("__c")]), Some("name"), "entry", vec![
                        s_assign("flags", e_index(e_index(e_index(e_call("__elephc_refl_class", vec![e_index(e_var("entry"), e_int(0))]), e_str("p")), e_index(e_var("entry"), e_int(1))), e_str("flags"))),
                        s_if(
                            e_binop(e_binop(e_var("flags"), BinOp::BitAnd, e_int(4)), BinOp::And, e_binop(e_index(e_var("entry"), e_int(0)), BinOp::StrictNotEq, e_index(e_this_prop("__c"), e_str("n")))),
                            vec![
                                s_continue(1),
                            ],
                            vec![],
                            None,
                        ),
                        s_if(
                            e_binop(e_binop(e_var("filter"), BinOp::StrictNotEq, e_null()), BinOp::And, e_not(e_binop(e_var("flags"), BinOp::BitAnd, e_var("filter")))),
                            vec![
                                s_continue(1),
                            ],
                            vec![],
                            None,
                        ),
                        s_array_push("out", e_new("ReflectionProperty", vec![e_index(e_this_prop("__c"), e_str("n")), e_cast(CastType::String, e_var("name"))])),
                    ]),
                    s_if(
                        e_binop(e_binop(e_this_prop("__o"), BinOp::StrictNotEq, e_null()), BinOp::And, e_binop(e_binop(e_var("filter"), BinOp::StrictEq, e_null()), BinOp::Or, e_binop(e_var("filter"), BinOp::BitAnd, e_int(1)))),
                        vec![
                            s_foreach(e_call("__elephc_refl_dynamic", vec![e_this_prop("__o")]), Some("name"), "value", vec![
                                s_array_push("out", e_new("ReflectionProperty", vec![e_this_prop("__o"), e_cast(CastType::String, e_var("name"))])),
                            ]),
                        ],
                        vec![],
                        None,
                    ),
                    s_return(e_var("out")),
                ]),
        )
        .method(
            method("hasConstant")
                .param("name", TypeExpr::Str)
                .returns(TypeExpr::Bool)
                .body(vec![
                    s_return(e_call("isset", vec![e_index(e_call("__elephc_refl_constants", vec![e_this_prop("__c")]), e_var("name"))])),
                ]),
        )
        .method(
            method("getConstants")
                .param_default("filter", t_nullable(TypeExpr::Int), e_null())
                .returns(t_array())
                .body(vec![
                    s_assign("out", e_array(vec![])),
                    s_foreach(e_call("__elephc_refl_constants", vec![e_this_prop("__c")]), Some("name"), "owner", vec![
                        s_assign("k", e_index(e_index(e_call("__elephc_refl_class", vec![e_var("owner")]), e_str("c")), e_var("name"))),
                        s_if(
                            e_binop(e_binop(e_var("filter"), BinOp::StrictEq, e_null()), BinOp::Or, e_binop(e_index(e_var("k"), e_str("flags")), BinOp::BitAnd, e_var("filter"))),
                            vec![
                                s_array_assign("out", e_var("name"), e_call("__elephc_refl_constant_value", vec![e_var("owner"), e_var("name"), e_var("k")])),
                            ],
                            vec![],
                            None,
                        ),
                    ]),
                    s_return(e_var("out")),
                ]),
        )
        .method(
            method("getReflectionConstants")
                .param_default("filter", t_nullable(TypeExpr::Int), e_null())
                .returns(t_array())
                .body(vec![
                    s_assign("out", e_array(vec![])),
                    s_foreach(e_call("__elephc_refl_constants", vec![e_this_prop("__c")]), Some("name"), "owner", vec![
                        s_if(
                            e_binop(e_binop(e_var("filter"), BinOp::StrictEq, e_null()), BinOp::Or, e_binop(e_index(e_index(e_index(e_call("__elephc_refl_class", vec![e_var("owner")]), e_str("c")), e_var("name")), e_str("flags")), BinOp::BitAnd, e_var("filter"))),
                            vec![
                                s_array_push("out", e_new("ReflectionClassConstant", vec![e_index(e_this_prop("__c"), e_str("n")), e_cast(CastType::String, e_var("name"))])),
                            ],
                            vec![],
                            None,
                        ),
                    ]),
                    s_return(e_var("out")),
                ]),
        )
        .method(
            method("getConstant")
                .param("name", TypeExpr::Str)
                .returns(t_mixed())
                .body(vec![
                    s_assign("owner", e_null_coalesce(e_index(e_call("__elephc_refl_constants", vec![e_this_prop("__c")]), e_var("name")), e_null())),
                    s_if(
                        e_binop(e_var("owner"), BinOp::StrictEq, e_null()),
                        vec![
                            s_if(
                                e_binop(e_const("PHP_VERSION_ID"), BinOp::GtEq, e_int(80500)),
                                vec![
                                    s_expr(e_call("__elephc_refl_deprecated", vec![e_str("ReflectionClass::getConstant() for a non-existent constant is deprecated, use ReflectionClass::hasConstant() to check if the constant exists")])),
                                ],
                                vec![],
                                None,
                            ),
                            s_return(e_bool(false)),
                        ],
                        vec![],
                        None,
                    ),
                    s_return(e_call("__elephc_refl_constant_value", vec![e_var("owner"), e_var("name"), e_index(e_index(e_call("__elephc_refl_class", vec![e_var("owner")]), e_str("c")), e_var("name"))])),
                ]),
        )
        .method(
            method("getReflectionConstant")
                .param("name", TypeExpr::Str)
                .returns(t_union(vec![t_class("ReflectionClassConstant"), TypeExpr::False]))
                .body(vec![
                    s_return(e_ternary(e_method_call(e_this(), "hasConstant", vec![e_var("name")]), e_new("ReflectionClassConstant", vec![e_index(e_this_prop("__c"), e_str("n")), e_var("name")]), e_bool(false))),
                ]),
        )
        .method(
            method("getInterfaces")
                .returns(t_array())
                .body(vec![
                    s_assign("out", e_array(vec![])),
                    s_foreach(e_call("__elephc_refl_interfaces", vec![e_this_prop("__c")]), None, "name", vec![
                        s_array_assign("out", e_var("name"), e_call("__elephc_refl_make_class", vec![e_var("name")])),
                    ]),
                    s_return(e_var("out")),
                ]),
        )
        .method(
            method("getInterfaceNames")
                .returns(t_array())
                .body(vec![
                    s_return(e_call("__elephc_refl_array", vec![e_call("__elephc_refl_interfaces", vec![e_this_prop("__c")])])),
                ]),
        )
        .method(
            method("isInterface")
                .returns(TypeExpr::Bool)
                .body(vec![
                    s_return(e_binop(e_index(e_this_prop("__c"), e_str("kind")), BinOp::StrictEq, e_str("i"))),
                ]),
        )
        .method(
            method("getTraits")
                .returns(t_array())
                .body(vec![
                    s_assign("out", e_array(vec![])),
                    s_foreach(e_method_call(e_this(), "getTraitNames", vec![]), None, "name", vec![
                        s_array_assign("out", e_var("name"), e_call("__elephc_refl_make_class", vec![e_var("name")])),
                    ]),
                    s_return(e_var("out")),
                ]),
        )
        .method(
            method("getTraitNames")
                .returns(t_array())
                .body(vec![
                    s_return(e_call("__elephc_refl_array", vec![e_null_coalesce(e_index(e_this_prop("__c"), e_str("tr")), e_array(vec![]))])),
                ]),
        )
        .method(
            method("getTraitAliases")
                .returns(t_array())
                .body(vec![
                    s_return(e_call("__elephc_refl_array", vec![e_null_coalesce(e_index(e_this_prop("__c"), e_str("alias")), e_array(vec![]))])),
                ]),
        )
        .method(
            method("isTrait")
                .returns(TypeExpr::Bool)
                .body(vec![
                    s_return(e_binop(e_index(e_this_prop("__c"), e_str("kind")), BinOp::StrictEq, e_str("t"))),
                ]),
        )
        .method(
            method("isEnum")
                .returns(TypeExpr::Bool)
                .body(vec![
                    s_return(e_binop(e_index(e_this_prop("__c"), e_str("kind")), BinOp::StrictEq, e_str("e"))),
                ]),
        )
        .method(
            method("isAbstract")
                .returns(TypeExpr::Bool)
                .body(vec![
                    s_return(e_call("__elephc_refl_is_abstract", vec![e_this_prop("__c")])),
                ]),
        )
        .method(
            method("isFinal")
                .returns(TypeExpr::Bool)
                .body(vec![
                    s_return(e_binop(e_binop(e_null_coalesce(e_index(e_this_prop("__c"), e_str("flags")), e_int(0)), BinOp::BitAnd, e_int(32)), BinOp::StrictNotEq, e_int(0))),
                ]),
        )
        .method(
            method("isReadOnly")
                .returns(TypeExpr::Bool)
                .body(vec![
                    s_return(e_binop(e_binop(e_null_coalesce(e_index(e_this_prop("__c"), e_str("flags")), e_int(0)), BinOp::BitAnd, e_int(65536)), BinOp::StrictNotEq, e_int(0))),
                ]),
        )
        .method(
            method("getModifiers")
                .returns(TypeExpr::Int)
                .body(vec![
                    s_return(e_null_coalesce(e_index(e_this_prop("__c"), e_str("flags")), e_int(0))),
                ]),
        )
        .method(
            method("isInstance")
                .param("object", t_mixed())
                .param_attr_with("__ElephcType", vec![e_str("object")])
                .returns(TypeExpr::Bool)
                .body(vec![
                    s_assign("object", e_call("__elephc_refl_arg", vec![e_var("object"), e_str("object"), e_str("ReflectionClass::isInstance"), e_int(1), e_str("object")])),
                    s_return(e_call("__elephc_refl_is_instance", vec![e_var("object"), e_this_prop("__c")])),
                ]),
        )
        .method(
            method("newInstance")
                .variadic("args", Some(t_mixed()))
                .returns(t_class("object"))
                .body(vec![
                    s_return(e_method_call(e_this(), "__elephc_new", vec![e_var("args"), e_call("array_key_exists", vec![e_int(0), e_var("args")])])),
                ]),
        )
        .method(
            method("__elephc_new")
                .protected()
                .param("args", t_array())
                .param("counted", TypeExpr::Bool)
                .returns(t_class("object"))
                .body(vec![
                    s_assign("name", e_index(e_this_prop("__c"), e_str("n"))),
                    s_assign("ctor", e_call("__elephc_refl_constructor", vec![e_this_prop("__c")])),
                    s_if(
                        e_binop(e_binop(e_index(e_this_prop("__c"), e_str("kind")), BinOp::StrictNotEq, e_str("c")), BinOp::Or, e_method_call(e_this(), "isAbstract", vec![])),
                        vec![
                            s_expr(e_call("__elephc_refl_refuse_instance", vec![e_this_prop("__c")])),
                        ],
                        vec![],
                        None,
                    ),
                    s_assign("refused", e_null()),
                    s_if(
                        e_binop(e_var("name"), BinOp::StrictEq, e_str("Generator")),
                        vec![
                            s_assign("refused", e_new("Error", vec![e_str("The \"Generator\" class is reserved for internal use and cannot be manually instantiated")])),
                        ],
                        vec![
                            (e_binop(e_var("name"), BinOp::StrictEq, e_str("Closure")), vec![
                                s_assign("refused", e_new("Error", vec![e_str("Instantiation of class Closure is not allowed")])),
                            ]),
                            (e_binop(e_var("name"), BinOp::StrictEq, e_str("Directory")), vec![
                                s_assign("refused", e_new("Error", vec![e_str(crate::types::checker::builtin_directory::CONSTRUCTION_ERROR)])),
                            ]),
                        ],
                        None,
                    ),
                    s_if(
                        e_binop(e_binop(e_var("ctor"), BinOp::StrictEq, e_null()), BinOp::Or, e_binop(e_var("refused"), BinOp::StrictNotEq, e_null())),
                        vec![
                            s_if(
                                e_var("counted"),
                                vec![
                                    s_throw(e_new("ReflectionException", vec![e_binop(e_binop(e_str("Class "), BinOp::Concat, e_var("name")), BinOp::Concat, e_str(" does not have a constructor, so you cannot pass any constructor arguments")), e_int(0), e_var("refused")])),
                                ],
                                vec![],
                                None,
                            ),
                            s_if(
                                e_binop(e_var("refused"), BinOp::StrictNotEq, e_null()),
                                vec![
                                    s_throw(e_var("refused")),
                                ],
                                vec![],
                                None,
                            ),
                            s_return(e_new_dynamic(e_var("name"), vec![])),
                        ],
                        vec![],
                        None,
                    ),
                    s_assign("owner", e_index(e_index(e_call("__elephc_refl_methods", vec![e_this_prop("__c")]), e_str("__construct")), e_int(0))),
                    s_if(
                        e_binop(e_binop(e_index(e_var("ctor"), e_str("flags")), BinOp::BitAnd, e_int(4)), BinOp::And, e_binop(e_var("owner"), BinOp::StrictNotEq, e_var("name"))),
                        vec![
                            s_throw(e_new("Error", vec![e_binop(e_binop(e_binop(e_str("Call to private "), BinOp::Concat, e_var("owner")), BinOp::Concat, e_str("::__construct() from scope ")), BinOp::Concat, e_var("name"))])),
                        ],
                        vec![],
                        None,
                    ),
                    s_if(
                        e_not(e_binop(e_index(e_var("ctor"), e_str("flags")), BinOp::BitAnd, e_int(1))),
                        vec![
                            s_throw(e_new("ReflectionException", vec![e_binop(e_str("Access to non-public constructor of class "), BinOp::Concat, e_var("name"))])),
                        ],
                        vec![],
                        None,
                    ),
                    s_if(
                        e_not(e_call("isset", vec![e_index(e_this_prop("__c"), e_str("int"))])),
                        vec![
                            s_assign("args", e_call("__elephc_refl_bind", vec![e_var("ctor"), e_binop(e_var("owner"), BinOp::Concat, e_str("::__construct")), e_var("args"), e_int(0)])),
                        ],
                        vec![],
                        None,
                    ),
                    s_return(e_new_dynamic(e_var("name"), vec![e_spread(e_var("args"))])),
                ]),
        )
        .method(
            method("newInstanceWithoutConstructor")
                .returns(t_class("object"))
                .body(vec![
                    s_if(
                        e_binop(e_call("isset", vec![e_index(e_this_prop("__c"), e_str("int"))]), BinOp::And, e_binop(e_binop(e_index(e_this_prop("__c"), e_str("flags")), BinOp::BitAnd, e_int(32)), BinOp::And, e_binop(e_index(e_this_prop("__c"), e_str("n")), BinOp::StrictNotEq, e_str("Directory")))),
                        vec![
                            s_throw(e_new("ReflectionException", vec![e_binop(e_binop(e_str("Class "), BinOp::Concat, e_index(e_this_prop("__c"), e_str("n"))), BinOp::Concat, e_str(" is an internal class marked as final that cannot be instantiated without invoking its constructor"))])),
                        ],
                        vec![],
                        None,
                    ),
                    s_return(e_call("__elephc_refl_instance", vec![e_index(e_this_prop("__c"), e_str("n"))])),
                ]),
        )
        .method(
            method("newInstanceArgs")
                .param_default("args", t_mixed(), e_array(vec![]))
                .param_attr_with("__ElephcType", vec![e_str("array")])
                .returns(t_nullable(t_class("object")))
                .body(vec![
                    s_if(
                        e_not(e_call("is_array", vec![e_var("args")])),
                        vec![
                            s_throw(e_new("TypeError", vec![e_binop(e_binop(e_str("ReflectionClass::newInstanceArgs(): Argument #1 ($args) must be of type array, "), BinOp::Concat, e_call("__elephc_refl_given", vec![e_var("args")])), BinOp::Concat, e_str(" given"))])),
                        ],
                        vec![],
                        None,
                    ),
                    s_return(e_method_call(e_this(), "__elephc_new", vec![e_var("args"), e_binop(e_var("args"), BinOp::StrictNotEq, e_array(vec![]))])),
                ]),
        )
        .method(
            method("newLazyGhost")
                .param("initializer", t_class("callable"))
                .param_default("options", TypeExpr::Int, e_int(0))
                .keep_unread_params()
                .returns(t_class("object"))
                .body(vec![
                    s_throw(e_call("__elephc_refl_no_lazy", vec![])),
                ]),
        )
        .method(
            method("newLazyProxy")
                .param("factory", t_class("callable"))
                .param_default("options", TypeExpr::Int, e_int(0))
                .keep_unread_params()
                .returns(t_class("object"))
                .body(vec![
                    s_throw(e_call("__elephc_refl_no_lazy", vec![])),
                ]),
        )
        .method(
            method("resetAsLazyGhost")
                .param("object", t_class("object"))
                .param("initializer", t_class("callable"))
                .param_default("options", TypeExpr::Int, e_int(0))
                .keep_unread_params()
                .returns(TypeExpr::Void)
                .body(vec![
                    s_throw(e_call("__elephc_refl_no_lazy", vec![])),
                ]),
        )
        .method(
            method("resetAsLazyProxy")
                .param("object", t_class("object"))
                .param("factory", t_class("callable"))
                .param_default("options", TypeExpr::Int, e_int(0))
                .keep_unread_params()
                .returns(TypeExpr::Void)
                .body(vec![
                    s_throw(e_call("__elephc_refl_no_lazy", vec![])),
                ]),
        )
        .method(
            method("initializeLazyObject")
                .param("object", t_class("object"))
                .returns(t_class("object"))
                .body(vec![
                    s_return(e_var("object")),
                ]),
        )
        .method(
            method("isUninitializedLazyObject")
                .param("object", t_class("object"))
                .keep_unread_params()
                .returns(TypeExpr::Bool)
                .body(vec![
                    s_return(e_bool(false)),
                ]),
        )
        .method(
            method("markLazyObjectAsInitialized")
                .param("object", t_class("object"))
                .returns(t_class("object"))
                .body(vec![
                    s_return(e_var("object")),
                ]),
        )
        .method(
            method("getLazyInitializer")
                .param("object", t_class("object"))
                .keep_unread_params()
                .returns(t_nullable(t_class("callable")))
                .body(vec![
                    s_return(e_null()),
                ]),
        )
        .method(
            method("__elephc_parent_name")
                .protected()
                .returns(TypeExpr::Str)
                .body(vec![
                    s_assign("parent", e_call("__elephc_refl_class", vec![e_index(e_this_prop("__c"), e_str("parent"))])),
                    s_return(e_ternary(e_binop(e_var("parent"), BinOp::StrictEq, e_null()), e_index(e_this_prop("__c"), e_str("parent")), e_index(e_var("parent"), e_str("n")))),
                ]),
        )
        .method(
            method("getParentClass")
                .returns(t_union(vec![t_class("ReflectionClass"), TypeExpr::False]))
                .body(vec![
                    s_return(e_ternary(e_call("isset", vec![e_index(e_this_prop("__c"), e_str("parent"))]), e_call("__elephc_refl_make_class", vec![e_index(e_this_prop("__c"), e_str("parent"))]), e_bool(false))),
                ]),
        )
        .method(
            method("isSubclassOf")
                .param("class", t_union(vec![t_class("ReflectionClass"), TypeExpr::Str]))
                .returns(TypeExpr::Bool)
                .body(vec![
                    s_if(
                        e_call("is_string", vec![e_var("class")]),
                        vec![
                            s_assign("other", e_call("__elephc_refl_need_class", vec![e_var("class"), e_neg(e_int(1))])),
                        ],
                        vec![],
                        Some(vec![
                        s_assign("other", e_method_call(e_var("class"), "__elephc_record", vec![])),
                    ]),
                    ),
                    s_return(e_binop(e_binop(e_index(e_var("other"), e_str("n")), BinOp::StrictNotEq, e_index(e_this_prop("__c"), e_str("n"))), BinOp::And, e_call("__elephc_refl_is_a", vec![e_this_prop("__c"), e_index(e_var("other"), e_str("n"))]))),
                ]),
        )
        .method(
            method("getStaticProperties")
                .returns(t_array())
                .body(vec![
                    s_assign("out", e_array(vec![])),
                    s_foreach(e_call("__elephc_refl_properties", vec![e_this_prop("__c")]), Some("name"), "entry", vec![
                        s_assign("owner", e_call("__elephc_refl_class", vec![e_index(e_var("entry"), e_int(0))])),
                        s_assign("flags", e_index(e_index(e_index(e_var("owner"), e_str("p")), e_index(e_var("entry"), e_int(1))), e_str("flags"))),
                        s_if(
                            e_binop(e_not(e_binop(e_var("flags"), BinOp::BitAnd, e_int(16))), BinOp::Or, e_binop(e_binop(e_var("flags"), BinOp::BitAnd, e_int(4)), BinOp::And, e_binop(e_index(e_var("owner"), e_str("n")), BinOp::StrictNotEq, e_index(e_this_prop("__c"), e_str("n"))))),
                            vec![
                                s_continue(1),
                            ],
                            vec![],
                            None,
                        ),
                        s_if(
                            e_not(e_call("__elephc_refl_x_initialized", vec![e_index(e_var("owner"), e_str("id")), e_index(e_var("entry"), e_int(1)), e_null()])),
                            vec![
                                s_continue(1),
                            ],
                            vec![],
                            None,
                        ),
                        s_array_assign("out", e_var("name"), e_call("__elephc_refl_x_get", vec![e_index(e_var("owner"), e_str("id")), e_index(e_var("entry"), e_int(1)), e_null()])),
                    ]),
                    s_return(e_var("out")),
                ]),
        )
        .method(
            method("__elephc_static")
                .protected()
                .param("name", TypeExpr::Str)
                .returns(t_mixed())
                .body(vec![
                    s_assign("entry", e_null_coalesce(e_index(e_call("__elephc_refl_properties", vec![e_this_prop("__c")]), e_var("name")), e_null())),
                    s_if(
                        e_binop(e_var("entry"), BinOp::StrictEq, e_null()),
                        vec![
                            s_return(e_null()),
                        ],
                        vec![],
                        None,
                    ),
                    s_assign("owner", e_call("__elephc_refl_class", vec![e_index(e_var("entry"), e_int(0))])),
                    s_assign("flags", e_index(e_index(e_index(e_var("owner"), e_str("p")), e_index(e_var("entry"), e_int(1))), e_str("flags"))),
                    s_return(e_ternary(e_binop(e_binop(e_var("flags"), BinOp::BitAnd, e_int(16)), BinOp::And, e_binop(e_not(e_binop(e_var("flags"), BinOp::BitAnd, e_int(4))), BinOp::Or, e_binop(e_index(e_var("owner"), e_str("n")), BinOp::StrictEq, e_index(e_this_prop("__c"), e_str("n"))))), e_array(vec![e_var("owner"), e_index(e_var("entry"), e_int(1))]), e_null())),
                ]),
        )
        .method(
            method("getStaticPropertyValue")
                .param("name", TypeExpr::Str)
                .param_default("default", t_mixed(), e_null())
                .param_attr_with("__ElephcType", vec![e_str("mixed"), e_str("required by the caller")])
                .returns(t_mixed())
                .body(vec![
                    s_assign("at", e_method_call(e_this(), "__elephc_static", vec![e_var("name")])),
                    s_if(
                        e_binop(e_binop(e_var("at"), BinOp::StrictNotEq, e_null()), BinOp::And, e_call("__elephc_refl_x_initialized", vec![e_index(e_index(e_var("at"), e_int(0)), e_str("id")), e_index(e_var("at"), e_int(1)), e_null()])),
                        vec![
                            s_return(e_call("__elephc_refl_x_get", vec![e_index(e_index(e_var("at"), e_int(0)), e_str("id")), e_index(e_var("at"), e_int(1)), e_null()])),
                        ],
                        vec![],
                        None,
                    ),
                    s_if(
                        e_binop(e_call("func_num_args", vec![]), BinOp::Gt, e_int(1)),
                        vec![
                            s_return(e_var("default")),
                        ],
                        vec![],
                        None,
                    ),
                    s_if(
                        e_binop(e_var("at"), BinOp::StrictNotEq, e_null()),
                        vec![
                            s_throw(e_new("Error", vec![e_binop(e_binop(e_binop(e_binop(e_str("Typed property "), BinOp::Concat, e_index(e_this_prop("__c"), e_str("n"))), BinOp::Concat, e_str("::$")), BinOp::Concat, e_var("name")), BinOp::Concat, e_str(" must not be accessed before initialization"))])),
                        ],
                        vec![],
                        None,
                    ),
                    s_throw(e_new("ReflectionException", vec![e_binop(e_binop(e_binop(e_binop(e_str("Property "), BinOp::Concat, e_index(e_this_prop("__c"), e_str("n"))), BinOp::Concat, e_str("::$")), BinOp::Concat, e_var("name")), BinOp::Concat, e_str(" does not exist"))])),
                ]),
        )
        .method(
            method("setStaticPropertyValue")
                .param("name", TypeExpr::Str)
                .param("value", t_mixed())
                .returns(TypeExpr::Void)
                .body(vec![
                    s_assign("at", e_method_call(e_this(), "__elephc_static", vec![e_var("name")])),
                    s_if(
                        e_binop(e_var("at"), BinOp::StrictEq, e_null()),
                        vec![
                            s_throw(e_new("ReflectionException", vec![e_binop(e_binop(e_binop(e_str("Class "), BinOp::Concat, e_index(e_this_prop("__c"), e_str("n"))), BinOp::Concat, e_str(" does not have a property named ")), BinOp::Concat, e_var("name"))])),
                        ],
                        vec![],
                        None,
                    ),
                    s_expr(e_call("__elephc_refl_x_set", vec![e_index(e_index(e_var("at"), e_int(0)), e_str("id")), e_index(e_var("at"), e_int(1)), e_null(), e_var("value")])),
                ]),
        )
        .method(
            method("getDefaultProperties")
                .returns(t_array())
                .body(vec![
                    s_assign("static", e_array(vec![])),
                    s_assign("instance", e_array(vec![])),
                    s_foreach(e_call("__elephc_refl_properties", vec![e_this_prop("__c")]), Some("name"), "entry", vec![
                        s_assign("owner", e_call("__elephc_refl_class", vec![e_index(e_var("entry"), e_int(0))])),
                        s_assign("p", e_index(e_index(e_var("owner"), e_str("p")), e_index(e_var("entry"), e_int(1)))),
                        s_if(
                            e_binop(e_binop(e_index(e_var("p"), e_str("flags")), BinOp::BitAnd, e_int(4)), BinOp::And, e_binop(e_index(e_var("owner"), e_str("n")), BinOp::StrictNotEq, e_index(e_this_prop("__c"), e_str("n")))),
                            vec![
                                s_continue(1),
                            ],
                            vec![],
                            None,
                        ),
                        s_if(
                            e_binop(e_binop(e_index(e_var("p"), e_str("flags")), BinOp::BitAnd, e_int(512)), BinOp::Or, e_binop(e_not(e_call("isset", vec![e_index(e_var("p"), e_str("dv"))])), BinOp::And, e_call("isset", vec![e_index(e_var("p"), e_str("t"))]))),
                            vec![
                                s_continue(1),
                            ],
                            vec![],
                            None,
                        ),
                        s_assign("value", e_ternary(e_call("isset", vec![e_index(e_var("p"), e_str("dv"))]), e_call("__elephc_refl_x_value", vec![e_index(e_var("p"), e_str("dv"))]), e_null())),
                        s_if(
                            e_binop(e_index(e_var("p"), e_str("flags")), BinOp::BitAnd, e_int(16)),
                            vec![
                                s_array_assign("static", e_var("name"), e_var("value")),
                            ],
                            vec![],
                            Some(vec![
                            s_array_assign("instance", e_var("name"), e_var("value")),
                        ]),
                        ),
                    ]),
                    s_foreach(e_var("instance"), Some("name"), "value", vec![
                        s_array_assign("static", e_var("name"), e_var("value")),
                    ]),
                    s_return(e_var("static")),
                ]),
        )
        .method(
            method("isIterable")
                .returns(TypeExpr::Bool)
                .body(vec![
                    s_return(e_binop(e_binop(e_binop(e_index(e_this_prop("__c"), e_str("kind")), BinOp::StrictEq, e_str("c")), BinOp::And, e_not(e_method_call(e_this(), "isAbstract", vec![]))), BinOp::And, e_call("__elephc_refl_is_a", vec![e_this_prop("__c"), e_str("Traversable")]))),
                ]),
        )
        .method(
            method("isIterateable")
                .returns(TypeExpr::Bool)
                .body(vec![
                    s_return(e_method_call(e_this(), "isIterable", vec![])),
                ]),
        )
        .method(
            method("implementsInterface")
                .param("interface", t_union(vec![t_class("ReflectionClass"), TypeExpr::Str]))
                .returns(TypeExpr::Bool)
                .body(vec![
                    s_if(
                        e_call("is_string", vec![e_var("interface")]),
                        vec![
                            s_assign("other", e_call("__elephc_refl_class", vec![e_var("interface")])),
                            s_if(
                                e_binop(e_var("other"), BinOp::StrictEq, e_null()),
                                vec![
                                    s_throw(e_new("ReflectionException", vec![e_binop(e_binop(e_str("Interface \""), BinOp::Concat, e_var("interface")), BinOp::Concat, e_str("\" does not exist"))])),
                                ],
                                vec![],
                                None,
                            ),
                        ],
                        vec![],
                        Some(vec![
                        s_assign("other", e_method_call(e_var("interface"), "__elephc_record", vec![])),
                    ]),
                    ),
                    s_if(
                        e_binop(e_index(e_var("other"), e_str("kind")), BinOp::StrictNotEq, e_str("i")),
                        vec![
                            s_throw(e_new("ReflectionException", vec![e_binop(e_index(e_var("other"), e_str("n")), BinOp::Concat, e_str(" is not an interface"))])),
                        ],
                        vec![],
                        None,
                    ),
                    s_return(e_call("__elephc_refl_is_a", vec![e_this_prop("__c"), e_index(e_var("other"), e_str("n"))])),
                ]),
        )
        .method(
            method("getExtension")
                .returns(t_nullable(t_class("ReflectionExtension")))
                .body(vec![
                    s_return(e_ternary(e_call("isset", vec![e_index(e_this_prop("__c"), e_str("ext"))]), e_new("ReflectionExtension", vec![e_index(e_this_prop("__c"), e_str("ext"))]), e_null())),
                ]),
        )
        .method(
            method("getExtensionName")
                .returns(t_union(vec![TypeExpr::Str, TypeExpr::False]))
                .body(vec![
                    s_return(e_null_coalesce(e_index(e_this_prop("__c"), e_str("ext")), e_bool(false))),
                ]),
        )
        .method(
            method("inNamespace")
                .returns(TypeExpr::Bool)
                .body(vec![
                    s_return(e_binop(e_call("strpos", vec![e_index(e_this_prop("__c"), e_str("n")), e_str("\\")]), BinOp::StrictNotEq, e_bool(false))),
                ]),
        )
        .method(
            method("getNamespaceName")
                .returns(TypeExpr::Str)
                .body(vec![
                    s_assign("at", e_call("strrpos", vec![e_index(e_this_prop("__c"), e_str("n")), e_str("\\")])),
                    s_return(e_ternary(e_binop(e_var("at"), BinOp::StrictEq, e_bool(false)), e_str(""), e_call("substr", vec![e_index(e_this_prop("__c"), e_str("n")), e_int(0), e_var("at")]))),
                ]),
        )
        .method(
            method("getShortName")
                .returns(TypeExpr::Str)
                .body(vec![
                    s_assign("at", e_call("strrpos", vec![e_index(e_this_prop("__c"), e_str("n")), e_str("\\")])),
                    s_return(e_ternary(e_binop(e_var("at"), BinOp::StrictEq, e_bool(false)), e_index(e_this_prop("__c"), e_str("n")), e_call("substr", vec![e_index(e_this_prop("__c"), e_str("n")), e_binop(e_var("at"), BinOp::Add, e_int(1))]))),
                ]),
        )
        .method(
            method("getAttributes")
                .param_default("name", t_nullable(TypeExpr::Str), e_null())
                .param_default("flags", TypeExpr::Int, e_int(0))
                .returns(t_array())
                .body(vec![
                    s_return(e_call("__elephc_refl_attributes", vec![e_null_coalesce(e_index(e_this_prop("__c"), e_str("attr")), e_null()), e_int(1), e_var("name"), e_var("flags")])),
                ]),
        )
        .build()
}

/// `__elephc_refl_is_hooked` — transcribed from the PHP form.
fn decl_fn_elephc_refl_is_hooked() -> Stmt {
    function("__elephc_refl_is_hooked")
        .param("c", t_mixed())
        .returns(TypeExpr::Bool)
        .body(vec![
            s_foreach(e_call("__elephc_refl_properties", vec![e_var("c")]), None, "entry", vec![
                s_assign("p", e_index(e_index(e_call("__elephc_refl_class", vec![e_index(e_var("entry"), e_int(0))]), e_str("p")), e_index(e_var("entry"), e_int(1)))),
                s_if(
                    e_binop(e_call("isset", vec![e_index(e_var("p"), e_str("get"))]), BinOp::Or, e_call("isset", vec![e_index(e_var("p"), e_str("set"))])),
                    vec![
                        s_return(e_bool(true)),
                    ],
                    vec![],
                    None,
                ),
            ]),
            s_return(e_bool(false)),
        ])
        .build()
}

/// `__elephc_refl_make_class` — transcribed from the PHP form.
fn decl_fn_elephc_refl_make_class() -> Stmt {
    function("__elephc_refl_make_class")
        .param("name", TypeExpr::Str)
        .returns(t_class("ReflectionClass"))
        .body(vec![
            s_assign("record", e_call("__elephc_refl_class", vec![e_var("name")])),
            s_return(e_ternary(e_binop(e_binop(e_var("record"), BinOp::StrictNotEq, e_null()), BinOp::And, e_binop(e_index(e_var("record"), e_str("kind")), BinOp::StrictEq, e_str("e"))), e_new("ReflectionEnum", vec![e_var("name")]), e_new("ReflectionClass", vec![e_var("name")]))),
        ])
        .build()
}

/// `__elephc_refl_is_abstract` — transcribed from the PHP form.
fn decl_fn_elephc_refl_is_abstract() -> Stmt {
    function("__elephc_refl_is_abstract")
        .param("c", t_mixed())
        .returns(TypeExpr::Bool)
        .body(vec![
            s_if(
                e_binop(e_null_coalesce(e_index(e_var("c"), e_str("flags")), e_int(0)), BinOp::BitAnd, e_int(64)),
                vec![
                    s_return(e_bool(true)),
                ],
                vec![],
                None,
            ),
            s_if(
                e_binop(e_binop(e_index(e_var("c"), e_str("kind")), BinOp::StrictEq, e_str("c")), BinOp::And, e_not(e_call("isset", vec![e_index(e_var("c"), e_str("int"))]))),
                vec![
                    s_return(e_bool(false)),
                ],
                vec![],
                None,
            ),
            s_foreach(e_call("__elephc_refl_methods", vec![e_var("c")]), None, "entry", vec![
                s_if(
                    e_binop(e_index(e_index(e_index(e_call("__elephc_refl_class", vec![e_index(e_var("entry"), e_int(0))]), e_str("m")), e_index(e_var("entry"), e_int(1))), e_str("flags")), BinOp::BitAnd, e_int(64)),
                    vec![
                        s_return(e_binop(e_index(e_var("c"), e_str("kind")), BinOp::StrictNotEq, e_str("e"))),
                    ],
                    vec![],
                    None,
                ),
            ]),
            s_return(e_bool(false)),
        ])
        .build()
}

/// `__elephc_refl_refuse_instance` — transcribed from the PHP form.
fn decl_fn_elephc_refl_refuse_instance() -> Stmt {
    function("__elephc_refl_refuse_instance")
        .param("class", t_mixed())
        .returns(TypeExpr::Void)
        .body(vec![
            s_assign("kinds", e_array_assoc(vec![(e_str("c"), e_str("abstract class")), (e_str("i"), e_str("interface")), (e_str("t"), e_str("trait")), (e_str("e"), e_str("enum"))])),
            s_throw(e_new("Error", vec![e_binop(e_binop(e_binop(e_str("Cannot instantiate "), BinOp::Concat, e_index(e_var("kinds"), e_index(e_var("class"), e_str("kind")))), BinOp::Concat, e_str(" ")), BinOp::Concat, e_index(e_var("class"), e_str("n")))])),
        ])
        .build()
}

/// `__elephc_refl_instance` — transcribed from the PHP form.
fn decl_fn_elephc_refl_instance() -> Stmt {
    function("__elephc_refl_instance")
        .param("name", TypeExpr::Str)
        .returns(t_mixed())
        .body(vec![
            s_assign("class", e_call("__elephc_refl_class", vec![e_var("name")])),
            s_if(
                e_binop(e_binop(e_var("class"), BinOp::StrictNotEq, e_null()), BinOp::And, e_binop(e_binop(e_index(e_var("class"), e_str("kind")), BinOp::StrictNotEq, e_str("c")), BinOp::Or, e_call("__elephc_refl_is_abstract", vec![e_var("class")]))),
                vec![
                    s_expr(e_call("__elephc_refl_refuse_instance", vec![e_var("class")])),
                ],
                vec![],
                None,
            ),
            s_return(e_call("__elephc_refl_op_alloc", vec![e_var("name")])),
        ])
        .build()
}

/// `__elephc_refl_deprecated` — transcribed from the PHP form.
fn decl_fn_elephc_refl_deprecated() -> Stmt {
    function("__elephc_refl_deprecated")
        .param("message", TypeExpr::Str)
        .returns(TypeExpr::Void)
        .body(vec![
            s_expr(e_call("__elephc_builtin_deprecated", vec![e_var("message")])),
        ])
        .build()
}

/// `ReflectionObject` — transcribed from the PHP form.
fn decl_class_reflectionobject() -> Stmt {
    class("ReflectionObject")
        .extends("ReflectionClass")
        .method(
            method("__construct")
                .param("object", t_mixed())
                .param_attr_with("__ElephcType", vec![e_str("object")])
                .body(vec![
                    s_expr(e_parent_call("__construct", vec![e_call("__elephc_refl_arg", vec![e_var("object"), e_str("object"), e_str("ReflectionObject::__construct"), e_int(1), e_str("object")])])),
                    s_prop_assign(e_this(), "__o", e_var("object")),
                ]),
        )
        .build()
}

/// `ReflectionEnum` — transcribed from the PHP form.
fn decl_class_reflectionenum() -> Stmt {
    class("ReflectionEnum")
        .extends("ReflectionClass")
        .method(
            method("__construct")
                .param("objectOrClass", t_mixed())
                .param_attr_with("__ElephcType", vec![e_str("object|string")])
                .body(vec![
                    s_expr(e_parent_call("__construct", vec![e_call("__elephc_refl_arg", vec![e_var("objectOrClass"), e_str("object|string"), e_str("ReflectionEnum::__construct"), e_int(1), e_str("objectOrClass")])])),
                    s_if(
                        e_binop(e_index(e_this_prop("__c"), e_str("kind")), BinOp::StrictNotEq, e_str("e")),
                        vec![
                            s_throw(e_new("ReflectionException", vec![e_binop(e_binop(e_str("Class \""), BinOp::Concat, e_index(e_this_prop("__c"), e_str("n"))), BinOp::Concat, e_str("\" is not an enum")), e_neg(e_int(1))])),
                        ],
                        vec![],
                        None,
                    ),
                ]),
        )
        .method(
            method("hasCase")
                .param("name", TypeExpr::Str)
                .returns(TypeExpr::Bool)
                .body(vec![
                    s_return(e_call("isset", vec![e_index(e_index(e_index(e_this_prop("__c"), e_str("c")), e_var("name")), e_str("case"))])),
                ]),
        )
        .method(
            method("getCase")
                .param("name", TypeExpr::Str)
                .returns(t_class("ReflectionEnumUnitCase"))
                .body(vec![
                    s_if(
                        e_not(e_method_call(e_this(), "hasConstant", vec![e_var("name")])),
                        vec![
                            s_throw(e_new("ReflectionException", vec![e_binop(e_binop(e_binop(e_binop(e_str("Case "), BinOp::Concat, e_index(e_this_prop("__c"), e_str("n"))), BinOp::Concat, e_str("::")), BinOp::Concat, e_var("name")), BinOp::Concat, e_str(" does not exist"))])),
                        ],
                        vec![],
                        None,
                    ),
                    s_if(
                        e_not(e_method_call(e_this(), "hasCase", vec![e_var("name")])),
                        vec![
                            s_throw(e_new("ReflectionException", vec![e_binop(e_binop(e_binop(e_index(e_this_prop("__c"), e_str("n")), BinOp::Concat, e_str("::")), BinOp::Concat, e_var("name")), BinOp::Concat, e_str(" is not a case"))])),
                        ],
                        vec![],
                        None,
                    ),
                    s_return(e_ternary(e_call("isset", vec![e_index(e_this_prop("__c"), e_str("back"))]), e_new("ReflectionEnumBackedCase", vec![e_index(e_this_prop("__c"), e_str("n")), e_var("name")]), e_new("ReflectionEnumUnitCase", vec![e_index(e_this_prop("__c"), e_str("n")), e_var("name")]))),
                ]),
        )
        .method(
            method("getCases")
                .returns(t_array())
                .body(vec![
                    s_assign("out", e_array(vec![])),
                    s_foreach(e_null_coalesce(e_index(e_this_prop("__c"), e_str("c")), e_array(vec![])), Some("name"), "k", vec![
                        s_if(
                            e_call("isset", vec![e_index(e_var("k"), e_str("case"))]),
                            vec![
                                s_array_push("out", e_method_call(e_this(), "getCase", vec![e_cast(CastType::String, e_var("name"))])),
                            ],
                            vec![],
                            None,
                        ),
                    ]),
                    s_return(e_var("out")),
                ]),
        )
        .method(
            method("isBacked")
                .returns(TypeExpr::Bool)
                .body(vec![
                    s_return(e_call("isset", vec![e_index(e_this_prop("__c"), e_str("back"))])),
                ]),
        )
        .method(
            method("getBackingType")
                .returns(t_nullable(t_class("ReflectionNamedType")))
                .body(vec![
                    s_if(
                        e_not(e_call("isset", vec![e_index(e_this_prop("__c"), e_str("back"))])),
                        vec![
                            s_return(e_null()),
                        ],
                        vec![],
                        None,
                    ),
                    s_assign("named", e_new("ReflectionNamedType", vec![])),
                    s_expr(e_method_call(e_var("named"), "__elephc_set", vec![e_index(e_this_prop("__c"), e_str("back"))])),
                    s_return(e_var("named")),
                ]),
        )
        .build()
}

/// `ReflectionExtension` — transcribed from the PHP form.
fn decl_class_reflectionextension() -> Stmt {
    class("ReflectionExtension")
        .implements("Stringable")
        .implements("Reflector")
        .prop("name", TypeExpr::Str, None)
        .protected_prop("__x", t_mixed(), None)
        .method(
            method("__clone")
                .private()
                .returns(TypeExpr::Void),
        )
        .method(
            method("__construct")
                .param("name", TypeExpr::Str)
                .body(vec![
                    s_assign("x", e_call("__elephc_refl_record", vec![e_binop(e_str("ext:"), BinOp::Concat, e_call("strtolower", vec![e_var("name")]))])),
                    s_if(
                        e_binop(e_binop(e_var("x"), BinOp::StrictEq, e_null()), BinOp::Or, e_not(e_call("extension_loaded", vec![e_var("name")]))),
                        vec![
                            s_throw(e_new("ReflectionException", vec![e_binop(e_binop(e_str("Extension \""), BinOp::Concat, e_var("name")), BinOp::Concat, e_str("\" does not exist"))])),
                        ],
                        vec![],
                        None,
                    ),
                    s_prop_assign(e_this(), "__x", e_var("x")),
                    s_prop_assign(e_this(), "name", e_index(e_var("x"), e_str("n"))),
                ]),
        )
        .method(
            method("__toString")
                .returns(TypeExpr::Str)
                .body(vec![
                    s_assign("out", e_binop(e_binop(e_binop(e_binop(e_binop(e_binop(e_str("Extension [ <persistent> extension #"), BinOp::Concat, e_method_call(e_this(), "__elephc_number", vec![])), BinOp::Concat, e_str(" ")), BinOp::Concat, e_this_prop("name")), BinOp::Concat, e_str(" version ")), BinOp::Concat, e_null_coalesce(e_method_call(e_this(), "getVersion", vec![]), e_str("<no_version>"))), BinOp::Concat, e_str(" ] {\n"))),
                    s_assign("deps", e_method_call(e_this(), "getDependencies", vec![])),
                    s_if(
                        e_binop(e_var("deps"), BinOp::StrictNotEq, e_array(vec![])),
                        vec![
                            s_assign("out", e_binop(e_var("out"), BinOp::Concat, e_str("\n  - Dependencies {\n"))),
                            s_foreach(e_var("deps"), Some("name"), "kind", vec![
                                s_assign("out", e_binop(e_var("out"), BinOp::Concat, e_binop(e_binop(e_binop(e_binop(e_str("    Dependency [ "), BinOp::Concat, e_var("name")), BinOp::Concat, e_str(" (")), BinOp::Concat, e_var("kind")), BinOp::Concat, e_str(") ]\n")))),
                            ]),
                            s_assign("out", e_binop(e_var("out"), BinOp::Concat, e_str("  }\n"))),
                        ],
                        vec![],
                        None,
                    ),
                    s_assign("constants", e_method_call(e_this(), "getConstants", vec![])),
                    s_if(
                        e_binop(e_var("constants"), BinOp::StrictNotEq, e_array(vec![])),
                        vec![
                            s_assign("out", e_binop(e_var("out"), BinOp::Concat, e_binop(e_binop(e_str("\n  - Constants ["), BinOp::Concat, e_call("count", vec![e_var("constants")])), BinOp::Concat, e_str("] {\n")))),
                            s_foreach(e_var("constants"), Some("name"), "value", vec![
                                s_assign("out", e_binop(e_var("out"), BinOp::Concat, e_binop(e_str("    "), BinOp::Concat, e_call("__elephc_refl_global_text", vec![e_cast(CastType::String, e_var("name")), e_var("value"), e_bool(false)])))),
                            ]),
                            s_assign("out", e_binop(e_var("out"), BinOp::Concat, e_str("  }\n"))),
                        ],
                        vec![],
                        None,
                    ),
                    s_assign("functions", e_method_call(e_this(), "getFunctions", vec![])),
                    s_if(
                        e_binop(e_var("functions"), BinOp::StrictNotEq, e_array(vec![])),
                        vec![
                            s_assign("out", e_binop(e_var("out"), BinOp::Concat, e_str("\n  - Functions {\n"))),
                            s_foreach(e_var("functions"), None, "f", vec![
                                s_assign("out", e_binop(e_var("out"), BinOp::Concat, e_call("__elephc_refl_function_text", vec![e_method_call(e_var("f"), "__elephc_record", vec![]), e_null(), e_null(), e_str("    "), e_null()]))),
                            ]),
                            s_assign("out", e_binop(e_var("out"), BinOp::Concat, e_str("  }\n"))),
                        ],
                        vec![],
                        None,
                    ),
                    s_assign("classes", e_method_call(e_this(), "getClasses", vec![])),
                    s_if(
                        e_binop(e_var("classes"), BinOp::StrictNotEq, e_array(vec![])),
                        vec![
                            s_assign("out", e_binop(e_var("out"), BinOp::Concat, e_binop(e_binop(e_str("\n  - Classes ["), BinOp::Concat, e_call("count", vec![e_var("classes")])), BinOp::Concat, e_str("] {")))),
                            s_foreach(e_var("classes"), None, "class", vec![
                                s_assign("out", e_binop(e_var("out"), BinOp::Concat, e_binop(e_str("\n"), BinOp::Concat, e_method_call(e_var("class"), "__elephc_text", vec![e_str("    ")])))),
                            ]),
                            s_assign("out", e_binop(e_var("out"), BinOp::Concat, e_str("  }\n"))),
                        ],
                        vec![],
                        None,
                    ),
                    s_return(e_binop(e_var("out"), BinOp::Concat, e_str("}\n"))),
                ]),
        )
        .method(
            method("__elephc_number")
                .protected()
                .returns(TypeExpr::Int)
                .body(vec![
                    s_assign("at", e_call("array_search", vec![e_this_prop("name"), e_call("get_loaded_extensions", vec![]), e_bool(true)])),
                    s_return(e_ternary(e_binop(e_var("at"), BinOp::StrictEq, e_bool(false)), e_int(0), e_var("at"))),
                ]),
        )
        .method(
            method("getName")
                .returns(TypeExpr::Str)
                .body(vec![
                    s_return(e_this_prop("name")),
                ]),
        )
        .method(
            method("getVersion")
                .returns(t_nullable(TypeExpr::Str))
                .body(vec![
                    s_assign("version", e_call("phpversion", vec![e_this_prop("name")])),
                    s_return(e_ternary(e_binop(e_var("version"), BinOp::StrictEq, e_bool(false)), e_null(), e_var("version"))),
                ]),
        )
        .method(
            method("getFunctions")
                .returns(t_array())
                .body(vec![
                    s_assign("out", e_array(vec![])),
                    s_foreach(e_null_coalesce(e_index(e_this_prop("__x"), e_str("f")), e_array(vec![])), None, "name", vec![
                        s_if(
                            e_binop(e_call("__elephc_refl_record", vec![e_binop(e_call("strtolower", vec![e_var("name")]), BinOp::Concat, e_str("()"))]), BinOp::StrictNotEq, e_null()),
                            vec![
                                s_array_assign("out", e_var("name"), e_new("ReflectionFunction", vec![e_var("name")])),
                            ],
                            vec![],
                            None,
                        ),
                    ]),
                    s_return(e_var("out")),
                ]),
        )
        .method(
            method("getConstants")
                .returns(t_array())
                .body(vec![
                    s_assign("out", e_array(vec![])),
                    s_assign("all", e_call("get_defined_constants", vec![])),
                    s_foreach(e_null_coalesce(e_index(e_this_prop("__x"), e_str("k")), e_array(vec![])), None, "name", vec![
                        s_if(
                            e_call("array_key_exists", vec![e_var("name"), e_var("all")]),
                            vec![
                                s_array_assign("out", e_var("name"), e_index(e_var("all"), e_var("name"))),
                            ],
                            vec![],
                            None,
                        ),
                    ]),
                    s_return(e_var("out")),
                ]),
        )
        .method(
            method("getINIEntries")
                .returns(t_array())
                .body(vec![
                    s_return(e_array(vec![])),
                ]),
        )
        .method(
            method("getClasses")
                .returns(t_array())
                .body(vec![
                    s_assign("out", e_array(vec![])),
                    s_foreach(e_null_coalesce(e_index(e_this_prop("__x"), e_str("c")), e_array(vec![])), None, "name", vec![
                        s_if(
                            e_binop(e_call("__elephc_refl_class", vec![e_var("name")]), BinOp::StrictNotEq, e_null()),
                            vec![
                                s_array_assign("out", e_var("name"), e_ternary(e_binop(e_index(e_call("__elephc_refl_class", vec![e_var("name")]), e_str("kind")), BinOp::StrictEq, e_str("e")), e_new("ReflectionEnum", vec![e_var("name")]), e_new("ReflectionClass", vec![e_var("name")]))),
                            ],
                            vec![],
                            None,
                        ),
                    ]),
                    s_return(e_var("out")),
                ]),
        )
        .method(
            method("getClassNames")
                .returns(t_array())
                .body(vec![
                    s_return(e_call("__elephc_refl_array", vec![e_null_coalesce(e_index(e_this_prop("__x"), e_str("c")), e_array(vec![]))])),
                ]),
        )
        .method(
            method("getDependencies")
                .returns(t_array())
                .body(vec![
                    s_assign("all", e_array_assoc(vec![(e_str("standard"), e_array_assoc(vec![(e_str("uri"), e_str("Required")), (e_str("session"), e_str("Optional"))])), (e_str("dom"), e_array_assoc(vec![(e_str("libxml"), e_str("Required")), (e_str("lexbor"), e_str("Required")), (e_str("domxml"), e_str("Conflicts"))])), (e_str("simplexml"), e_array_assoc(vec![(e_str("libxml"), e_str("Required")), (e_str("spl"), e_str("Required"))])), (e_str("xml"), e_array_assoc(vec![(e_str("libxml"), e_str("Required"))])), (e_str("xmlreader"), e_array_assoc(vec![(e_str("libxml"), e_str("Required"))])), (e_str("xmlwriter"), e_array_assoc(vec![(e_str("libxml"), e_str("Required"))])), (e_str("pdo"), e_array_assoc(vec![(e_str("spl"), e_str("Required"))])), (e_str("pdo_sqlite"), e_array_assoc(vec![(e_str("pdo"), e_str("Required"))])), (e_str("pdo_mysql"), e_array_assoc(vec![(e_str("pdo"), e_str("Required")), (e_str("mysqlnd"), e_str("Required"))])), (e_str("pdo_pgsql"), e_array_assoc(vec![(e_str("pdo"), e_str("Required"))])), (e_str("mysqli"), e_array_assoc(vec![(e_str("spl"), e_str("Required")), (e_str("mysqlnd"), e_str("Required"))])), (e_str("session"), e_array_assoc(vec![(e_str("hash"), e_str("Optional")), (e_str("spl"), e_str("Required"))])), (e_str("phar"), e_array_assoc(vec![(e_str("apc"), e_str("Optional")), (e_str("bz2"), e_str("Optional")), (e_str("openssl"), e_str("Optional")), (e_str("zlib"), e_str("Optional")), (e_str("standard"), e_str("Optional")), (e_str("hash"), e_str("Required")), (e_str("spl"), e_str("Required"))])), (e_str("soap"), e_array_assoc(vec![(e_str("libxml"), e_str("Required"))])), (e_str("uri"), e_array_assoc(vec![(e_str("lexbor"), e_str("Required"))]))])),
                    s_return(e_call("__elephc_refl_array", vec![e_null_coalesce(e_index(e_var("all"), e_call("strtolower", vec![e_this_prop("name")])), e_array(vec![]))])),
                ]),
        )
        .method(
            method("info")
                .returns(TypeExpr::Void)
                .body(vec![
                    s_expr(e_call("phpinfo", vec![e_int(8)])),
                ]),
        )
        .method(
            method("isPersistent")
                .returns(TypeExpr::Bool)
                .body(vec![
                    s_return(e_bool(true)),
                ]),
        )
        .method(
            method("isTemporary")
                .returns(TypeExpr::Bool)
                .body(vec![
                    s_return(e_bool(false)),
                ]),
        )
        .build()
}

/// `ReflectionZendExtension` — transcribed from the PHP form.
fn decl_class_reflectionzendextension() -> Stmt {
    class("ReflectionZendExtension")
        .implements("Stringable")
        .implements("Reflector")
        .prop("name", TypeExpr::Str, None)
        .method(
            method("__clone")
                .private()
                .returns(TypeExpr::Void),
        )
        .method(
            method("__construct")
                .param("name", TypeExpr::Str)
                .body(vec![
                    s_if(
                        e_binop(e_call("strtolower", vec![e_var("name")]), BinOp::StrictNotEq, e_str("zend opcache")),
                        vec![
                            s_throw(e_new("ReflectionException", vec![e_binop(e_binop(e_str("Zend Extension \""), BinOp::Concat, e_var("name")), BinOp::Concat, e_str("\" does not exist"))])),
                        ],
                        vec![],
                        None,
                    ),
                    s_prop_assign(e_this(), "name", e_str("Zend OPcache")),
                ]),
        )
        .method(
            method("__toString")
                .returns(TypeExpr::Str)
                .body(vec![
                    s_return(e_binop(e_binop(e_binop(e_binop(e_binop(e_binop(e_binop(e_binop(e_binop(e_binop(e_str("Zend Extension [ "), BinOp::Concat, e_this_prop("name")), BinOp::Concat, e_str(" ")), BinOp::Concat, e_const("PHP_VERSION")), BinOp::Concat, e_str(" ")), BinOp::Concat, e_method_call(e_this(), "getCopyright", vec![])), BinOp::Concat, e_str(" by ")), BinOp::Concat, e_method_call(e_this(), "getAuthor", vec![])), BinOp::Concat, e_str(" <")), BinOp::Concat, e_method_call(e_this(), "getURL", vec![])), BinOp::Concat, e_str("> ]\n"))),
                ]),
        )
        .method(
            method("getName")
                .returns(TypeExpr::Str)
                .body(vec![
                    s_return(e_this_prop("name")),
                ]),
        )
        .method(
            method("getVersion")
                .returns(TypeExpr::Str)
                .body(vec![
                    s_return(e_const("PHP_VERSION")),
                ]),
        )
        .method(
            method("getAuthor")
                .returns(TypeExpr::Str)
                .body(vec![
                    s_return(e_str("Zend Technologies")),
                ]),
        )
        .method(
            method("getURL")
                .returns(TypeExpr::Str)
                .body(vec![
                    s_return(e_str("http://www.zend.com/")),
                ]),
        )
        .method(
            method("getCopyright")
                .returns(TypeExpr::Str)
                .body(vec![
                    s_return(e_str("Copyright (c)")),
                ]),
        )
        .build()
}

/// `__elephc_refl_global_text` — transcribed from the PHP form.
fn decl_fn_elephc_refl_global_text() -> Stmt {
    function("__elephc_refl_global_text")
        .param("name", TypeExpr::Str)
        .param("v", t_mixed())
        .param("deprecated", TypeExpr::Bool)
        .returns(TypeExpr::Str)
        .body(vec![
            s_if(
                e_call("is_float", vec![e_var("v")]),
                vec![
                    s_assign("text", e_ternary(e_call("is_nan", vec![e_var("v")]), e_str("NAN"), e_cast(CastType::String, e_var("v")))),
                ],
                vec![],
                Some(vec![
                s_assign("text", e_ternary(e_call("is_array", vec![e_var("v")]), e_str("Array"), e_cast(CastType::String, e_var("v")))),
            ]),
            ),
            s_return(e_binop(e_binop(e_binop(e_binop(e_binop(e_binop(e_binop(e_binop(e_str("Constant [ <persistent"), BinOp::Concat, e_ternary(e_var("deprecated"), e_str(", deprecated"), e_str(""))), BinOp::Concat, e_str("> ")), BinOp::Concat, e_call("__elephc_refl_type_name", vec![e_var("v")])), BinOp::Concat, e_str(" ")), BinOp::Concat, e_var("name")), BinOp::Concat, e_str(" ] { ")), BinOp::Concat, e_var("text")), BinOp::Concat, e_str(" }\n"))),
        ])
        .build()
}

/// `ReflectionConstant` — transcribed from the PHP form.
fn decl_class_reflectionconstant() -> Stmt {
    class("ReflectionConstant")
        .implements("Stringable")
        .implements("Reflector")
        .prop("name", TypeExpr::Str, None)
        .protected_prop("__n", TypeExpr::Str, Some(e_str("")))
        .protected_prop("__k", t_mixed(), Some(e_null()))
        .method(
            method("__construct")
                .param("name", TypeExpr::Str)
                .body(vec![
                    s_assign("key", e_ternary(e_binop(e_binop(e_var("name"), BinOp::StrictNotEq, e_str("")), BinOp::And, e_binop(e_index(e_var("name"), e_int(0)), BinOp::StrictEq, e_str("\\"))), e_call("substr", vec![e_var("name"), e_int(1)]), e_var("name"))),
                    s_assign("at", e_call("strrpos", vec![e_var("key"), e_str("\\")])),
                    s_assign("all", e_call("get_defined_constants", vec![])),
                    s_assign("found", e_null()),
                    s_if(
                        e_binop(e_var("at"), BinOp::StrictEq, e_bool(false)),
                        vec![
                            s_if(
                                e_call("array_key_exists", vec![e_var("key"), e_var("all")]),
                                vec![
                                    s_assign("found", e_var("key")),
                                ],
                                vec![
                                (e_call("in_array", vec![e_call("strtolower", vec![e_var("key")]), e_array(vec![e_str("true"), e_str("false"), e_str("null")]), e_bool(true)]), vec![
                                    s_assign("found", e_call("strtoupper", vec![e_var("key")])),
                                ]),
                            ],
                                None,
                            ),
                        ],
                        vec![],
                        Some(vec![
                        s_assign("wanted", e_binop(e_call("strtolower", vec![e_call("substr", vec![e_var("key"), e_int(0), e_var("at")])]), BinOp::Concat, e_call("substr", vec![e_var("key"), e_var("at")]))),
                        s_foreach(e_var("all"), Some("candidate"), "value", vec![
                            s_assign("candidate", e_cast(CastType::String, e_var("candidate"))),
                            s_assign("cut", e_call("strrpos", vec![e_var("candidate"), e_str("\\")])),
                            s_if(
                                e_binop(e_binop(e_var("cut"), BinOp::StrictNotEq, e_bool(false)), BinOp::And, e_binop(e_binop(e_call("strtolower", vec![e_call("substr", vec![e_var("candidate"), e_int(0), e_var("cut")])]), BinOp::Concat, e_call("substr", vec![e_var("candidate"), e_var("cut")])), BinOp::StrictEq, e_var("wanted"))),
                                vec![
                                    s_assign("found", e_var("candidate")),
                                    s_break(1),
                                ],
                                vec![],
                                None,
                            ),
                        ]),
                    ]),
                    ),
                    s_if(
                        e_binop(e_var("found"), BinOp::StrictEq, e_null()),
                        vec![
                            s_throw(e_new("ReflectionException", vec![e_binop(e_binop(e_str("Constant \""), BinOp::Concat, e_var("name")), BinOp::Concat, e_str("\" does not exist"))])),
                        ],
                        vec![],
                        None,
                    ),
                    s_prop_assign(e_this(), "name", e_var("name")),
                    s_prop_assign(e_this(), "__n", e_var("found")),
                    s_assign("k", e_call("__elephc_refl_record", vec![e_binop(e_str("const:"), BinOp::Concat, e_var("found"))])),
                    s_if(
                        e_binop(e_var("k"), BinOp::StrictEq, e_null()),
                        vec![
                            s_assign("k", e_array(vec![])),
                            s_foreach(e_call("get_loaded_extensions", vec![]), None, "extension", vec![
                                s_assign("x", e_call("__elephc_refl_record", vec![e_binop(e_str("ext:"), BinOp::Concat, e_call("strtolower", vec![e_var("extension")]))])),
                                s_if(
                                    e_binop(e_binop(e_var("x"), BinOp::StrictNotEq, e_null()), BinOp::And, e_call("in_array", vec![e_var("found"), e_null_coalesce(e_index(e_var("x"), e_str("k")), e_array(vec![])), e_bool(true)])),
                                    vec![
                                        s_array_assign("k", e_str("ext"), e_index(e_var("x"), e_str("n"))),
                                        s_break(1),
                                    ],
                                    vec![],
                                    None,
                                ),
                            ]),
                        ],
                        vec![],
                        None,
                    ),
                    s_prop_assign(e_this(), "__k", e_var("k")),
                ]),
        )
        .method(
            method("getName")
                .returns(TypeExpr::Str)
                .body(vec![
                    s_return(e_this_prop("__n")),
                ]),
        )
        .method(
            method("getNamespaceName")
                .returns(TypeExpr::Str)
                .body(vec![
                    s_assign("at", e_call("strrpos", vec![e_this_prop("__n"), e_str("\\")])),
                    s_return(e_ternary(e_binop(e_var("at"), BinOp::StrictEq, e_bool(false)), e_str(""), e_call("substr", vec![e_this_prop("__n"), e_int(0), e_var("at")]))),
                ]),
        )
        .method(
            method("getShortName")
                .returns(TypeExpr::Str)
                .body(vec![
                    s_assign("at", e_call("strrpos", vec![e_this_prop("__n"), e_str("\\")])),
                    s_return(e_ternary(e_binop(e_var("at"), BinOp::StrictEq, e_bool(false)), e_this_prop("__n"), e_call("substr", vec![e_this_prop("__n"), e_binop(e_var("at"), BinOp::Add, e_int(1))]))),
                ]),
        )
        .method(
            method("getValue")
                .returns(t_mixed())
                .body(vec![
                    s_assign("n", e_this_prop("__n")),
                    s_if(
                        e_binop(e_var("n"), BinOp::StrictEq, e_str("TRUE")),
                        vec![
                            s_return(e_bool(true)),
                        ],
                        vec![],
                        None,
                    ),
                    s_if(
                        e_binop(e_var("n"), BinOp::StrictEq, e_str("FALSE")),
                        vec![
                            s_return(e_bool(false)),
                        ],
                        vec![],
                        None,
                    ),
                    s_if(
                        e_binop(e_var("n"), BinOp::StrictEq, e_str("NULL")),
                        vec![
                            s_return(e_null()),
                        ],
                        vec![],
                        None,
                    ),
                    s_return(e_index(e_call("get_defined_constants", vec![]), e_var("n"))),
                ]),
        )
        .method(
            method("isDeprecated")
                .returns(TypeExpr::Bool)
                .body(vec![
                    s_return(e_call("isset", vec![e_index(e_this_prop("__k"), e_str("depr"))])),
                ]),
        )
        .method(
            method("getFileName")
                .returns(t_union(vec![TypeExpr::Str, TypeExpr::False]))
                .body(vec![
                    s_return(e_call("__elephc_refl_file", vec![e_this_prop("__k")])),
                ]),
        )
        .method(
            method("getExtension")
                .returns(t_nullable(t_class("ReflectionExtension")))
                .body(vec![
                    s_assign("name", e_method_call(e_this(), "getExtensionName", vec![])),
                    s_return(e_ternary(e_binop(e_var("name"), BinOp::StrictEq, e_bool(false)), e_null(), e_new("ReflectionExtension", vec![e_var("name")]))),
                ]),
        )
        .method(
            method("getExtensionName")
                .returns(t_union(vec![TypeExpr::Str, TypeExpr::False]))
                .body(vec![
                    s_if(
                        e_not(e_call("isset", vec![e_index(e_this_prop("__k"), e_str("ext"))])),
                        vec![
                            s_return(e_bool(false)),
                        ],
                        vec![],
                        None,
                    ),
                    s_return(e_cast(CastType::String, e_index(e_this_prop("__k"), e_str("ext")))),
                ]),
        )
        .method(
            method("__toString")
                .returns(TypeExpr::Str)
                .body(vec![
                    s_assign("flags", e_array(vec![])),
                    s_if(
                        e_call("isset", vec![e_index(e_this_prop("__k"), e_str("ext"))]),
                        vec![
                            s_array_push("flags", e_str("persistent")),
                        ],
                        vec![],
                        None,
                    ),
                    s_if(
                        e_call("isset", vec![e_index(e_this_prop("__k"), e_str("nocache"))]),
                        vec![
                            s_array_push("flags", e_str("no_file_cache")),
                        ],
                        vec![],
                        None,
                    ),
                    s_if(
                        e_call("isset", vec![e_index(e_this_prop("__k"), e_str("depr"))]),
                        vec![
                            s_array_push("flags", e_str("deprecated")),
                        ],
                        vec![],
                        None,
                    ),
                    s_assign("v", e_method_call(e_this(), "getValue", vec![])),
                    s_return(e_binop(e_binop(e_binop(e_binop(e_binop(e_binop(e_binop(e_str("Constant [ "), BinOp::Concat, e_ternary(e_binop(e_var("flags"), BinOp::StrictEq, e_array(vec![])), e_str(""), e_binop(e_binop(e_str("<"), BinOp::Concat, e_call("implode", vec![e_str(", "), e_var("flags")])), BinOp::Concat, e_str("> ")))), BinOp::Concat, e_call("__elephc_refl_type_name", vec![e_var("v")])), BinOp::Concat, e_str(" ")), BinOp::Concat, e_this_prop("__n")), BinOp::Concat, e_str(" ] { ")), BinOp::Concat, e_ternary(e_call("is_array", vec![e_var("v")]), e_str("Array"), e_ternary(e_binop(e_call("is_float", vec![e_var("v")]), BinOp::And, e_call("is_nan", vec![e_var("v")])), e_str("NAN"), e_cast(CastType::String, e_var("v"))))), BinOp::Concat, e_str(" }\n"))),
                ]),
        )
        .method(
            method("getAttributes")
                .param_default("name", t_nullable(TypeExpr::Str), e_null())
                .param_default("flags", TypeExpr::Int, e_int(0))
                .returns(t_array())
                .body(vec![
                    s_return(e_call("__elephc_refl_attributes", vec![e_null_coalesce(e_index(e_this_prop("__k"), e_str("attr")), e_null()), e_int(64), e_var("name"), e_var("flags")])),
                ]),
        )
        .build()
}

/// `__elephc_refl_op_from` — transcribed from the PHP form.
fn decl_fn_elephc_refl_op_from() -> Stmt {
    function("__elephc_refl_op_from")
        .param("site", TypeExpr::Int)
        .param("made", t_class("object"))
        .keep_unread_params()
        .returns(t_class("object"))
        .body(vec![
            s_return(e_var("made")),
        ])
        .build()
}

/// `__elephc_refl_op_place` — transcribed from the PHP form.
fn decl_fn_elephc_refl_op_place() -> Stmt {
    function("__elephc_refl_op_place")
        .param("error", t_class("Throwable"))
        .param("line", TypeExpr::Int)
        .param("text", TypeExpr::Str)
        .param("frame", t_array())
        .keep_unread_params()
        .returns(TypeExpr::Void)
        .build()
}

/// `__elephc_refl_op_reference` — transcribed from the PHP form.
fn decl_fn_elephc_refl_op_reference() -> Stmt {
    function("__elephc_refl_op_reference")
        .param("array", t_array())
        .param("at", TypeExpr::Int)
        .keep_unread_params()
        .returns(TypeExpr::Int)
        .body(vec![
            s_return(e_int(0)),
        ])
        .build()
}

/// `__elephc_refl_reference` — transcribed from the PHP form.
fn decl_fn_elephc_refl_reference() -> Stmt {
    function("__elephc_refl_reference")
        .param("array", t_array())
        .param("at", TypeExpr::Int)
        .returns(TypeExpr::Int)
        .body(vec![
            s_return(e_call("__elephc_refl_op_reference", vec![e_var("array"), e_var("at")])),
        ])
        .build()
}

/// `ReflectionReference` — transcribed from the PHP form.
fn decl_class_reflectionreference() -> Stmt {
    class("ReflectionReference")
        .final_()
        .protected_prop("__i", TypeExpr::Str, Some(e_str("")))
        .protected_prop("__o", t_mixed(), Some(e_null()))
        .method(
            method("fromArrayElement")
                .static_()
                .param("array", t_array())
                .param("key", t_union(vec![TypeExpr::Int, TypeExpr::Str]))
                .returns(t_nullable(t_class("ReflectionReference")))
                .body(vec![
                    s_if(
                        e_not(e_call("array_key_exists", vec![e_var("key"), e_var("array")])),
                        vec![
                            s_throw(e_new("ReflectionException", vec![e_str("Array key not found")])),
                        ],
                        vec![],
                        None,
                    ),
                    s_assign("wanted", e_call("array_key_first", vec![e_array_assoc(vec![(e_var("key"), e_int(0))])])),
                    s_assign("at", e_int(0)),
                    s_foreach(e_call("array_keys", vec![e_var("array")]), None, "candidate", vec![
                        s_if(
                            e_binop(e_var("candidate"), BinOp::StrictEq, e_var("wanted")),
                            vec![
                                s_break(1),
                            ],
                            vec![],
                            None,
                        ),
                        s_expr(e_post_inc("at")),
                    ]),
                    s_assign("id", e_call("__elephc_refl_reference", vec![e_var("array"), e_var("at")])),
                    s_if(
                        e_binop(e_var("id"), BinOp::StrictEq, e_int(0)),
                        vec![
                            s_return(e_null()),
                        ],
                        vec![],
                        None,
                    ),
                    s_assign("reference", e_call("__elephc_refl_op_alloc", vec![e_str("ReflectionReference")])),
                    s_expr(e_method_call(e_var("reference"), "__elephc_set", vec![e_var("id"), e_call("array_slice", vec![e_var("array"), e_var("at"), e_int(1)])])),
                    s_return(e_var("reference")),
                ]),
        )
        .method(
            method("__elephc_set")
                .param("id", TypeExpr::Int)
                .param("cell", t_array())
                .returns(TypeExpr::Void)
                .body(vec![
                    s_static("salt", e_null()),
                    s_if(
                        e_binop(e_var("salt"), BinOp::StrictEq, e_null()),
                        vec![
                            s_assign("salt", e_binop(e_binop(e_call("random_int", vec![e_int(0), e_int(9223372036854775807)]), BinOp::Concat, e_str("-")), BinOp::Concat, e_call("random_int", vec![e_int(0), e_int(9223372036854775807)]))),
                        ],
                        vec![],
                        None,
                    ),
                    s_prop_assign(e_this(), "__i", e_call("sha1", vec![e_binop(e_var("id"), BinOp::Concat, e_var("salt")), e_bool(true)])),
                    s_prop_assign(e_this(), "__o", e_var("cell")),
                ]),
        )
        .method(
            method("getId")
                .returns(TypeExpr::Str)
                .body(vec![
                    s_return(e_this_prop("__i")),
                ]),
        )
        .method(
            method("__clone")
                .private()
                .returns(TypeExpr::Void),
        )
        .method(
            method("__construct")
                .private(),
        )
        .build()
}

/// `__elephc_refl_op_coroutine` — transcribed from the PHP form.
fn decl_fn_elephc_refl_op_coroutine() -> Stmt {
    function("__elephc_refl_op_coroutine")
        .param("coroutine", t_mixed())
        .param("part", TypeExpr::Int)
        .keep_unread_params()
        .returns(t_mixed())
        .body(vec![
            s_return(e_null()),
        ])
        .build()
}

/// `__elephc_refl_op_trace` — transcribed from the PHP form.
fn decl_fn_elephc_refl_op_trace() -> Stmt {
    function("__elephc_refl_op_trace")
        .param("coroutine", t_mixed())
        .param("options", TypeExpr::Int)
        .keep_unread_params()
        .returns(t_array())
        .body(vec![
            s_return(e_array(vec![])),
        ])
        .build()
}

/// `__elephc_refl_coroutine` — transcribed from the PHP form.
fn decl_fn_elephc_refl_coroutine() -> Stmt {
    function("__elephc_refl_coroutine")
        .param("coroutine", t_mixed())
        .param("part", TypeExpr::Int)
        .returns(t_mixed())
        .body(vec![
            s_return(e_call("__elephc_refl_op_coroutine", vec![e_var("coroutine"), e_var("part")])),
        ])
        .build()
}

/// `__elephc_refl_delegates` — transcribed from the PHP form.
fn decl_fn_elephc_refl_delegates() -> Stmt {
    function("__elephc_refl_delegates")
        .param("generator", t_mixed())
        .returns(t_array())
        .body(vec![
            s_assign("out", e_array(vec![e_var("generator")])),
            s_assign("inner", e_call("__elephc_refl_coroutine", vec![e_var("generator"), e_int(2)])),
            s_while(e_binop(e_var("inner"), BinOp::StrictNotEq, e_null()), vec![
                s_array_push("out", e_var("inner")),
                s_assign("inner", e_call("__elephc_refl_coroutine", vec![e_var("inner"), e_int(2)])),
            ]),
            s_return(e_var("out")),
        ])
        .build()
}

/// `__elephc_refl_generator_line` — transcribed from the PHP form.
fn decl_fn_elephc_refl_generator_line() -> Stmt {
    function("__elephc_refl_generator_line")
        .param("generator", t_mixed())
        .returns(TypeExpr::Int)
        .body(vec![
            s_if(
                e_call("__elephc_refl_coroutine", vec![e_var("generator"), e_int(5)]),
                vec![
                    s_assign("trace", e_call("__elephc_refl_op_trace", vec![e_var("generator"), e_int(2)])),
                    s_assign("count", e_call("count", vec![e_var("trace")])),
                    s_if(
                        e_binop(e_binop(e_var("count"), BinOp::Gt, e_int(1)), BinOp::And, e_call("isset", vec![e_index(e_index(e_var("trace"), e_binop(e_var("count"), BinOp::Sub, e_int(2))), e_str("line"))])),
                        vec![
                            s_return(e_index(e_index(e_var("trace"), e_binop(e_var("count"), BinOp::Sub, e_int(2))), e_str("line"))),
                        ],
                        vec![],
                        None,
                    ),
                ],
                vec![],
                None,
            ),
            s_assign("line", e_binop(e_call("__elephc_refl_coroutine", vec![e_var("generator"), e_int(1)]), BinOp::BitAnd, e_int(4294967295))),
            s_if(
                e_binop(e_var("line"), BinOp::Gt, e_int(0)),
                vec![
                    s_return(e_var("line")),
                ],
                vec![],
                None,
            ),
            s_return(e_null_coalesce(e_index(e_index(e_call("__elephc_refl_generator_function", vec![e_var("generator")]), e_int(0)), e_str("from")), e_int(0))),
        ])
        .build()
}

/// `__elephc_refl_visible_class` — transcribed from the PHP form.
fn decl_fn_elephc_refl_visible_class() -> Stmt {
    function("__elephc_refl_visible_class")
        .param("name", TypeExpr::Str)
        .returns(TypeExpr::Str)
        .body(vec![
            s_return(e_null_coalesce(e_call("__elephc_refl_record", vec![e_binop(e_str("anonymous:"), BinOp::Concat, e_var("name"))]), e_var("name"))),
        ])
        .build()
}

/// `__elephc_refl_generator_function` — transcribed from the PHP form.
fn decl_fn_elephc_refl_generator_function() -> Stmt {
    function("__elephc_refl_generator_function")
        .param("generator", t_mixed())
        .returns(t_array())
        .body(vec![
            s_assign("name", e_cast(CastType::String, e_call("__elephc_refl_coroutine", vec![e_var("generator"), e_int(6)]))),
            s_assign("f", e_call("__elephc_refl_record", vec![e_binop(e_str("closure:"), BinOp::Concat, e_var("name"))])),
            s_if(
                e_binop(e_var("f"), BinOp::StrictNotEq, e_null()),
                vec![
                    s_return(e_array(vec![e_var("f"), e_null(), e_neg(e_int(1))])),
                ],
                vec![],
                None,
            ),
            s_assign("at", e_call("strrpos", vec![e_var("name"), e_str("::")])),
            s_if(
                e_binop(e_var("at"), BinOp::StrictEq, e_bool(false)),
                vec![
                    s_return(e_array(vec![e_call("__elephc_refl_record", vec![e_binop(e_call("strtolower", vec![e_var("name")]), BinOp::Concat, e_str("()"))]), e_null(), e_neg(e_int(1))])),
                ],
                vec![],
                None,
            ),
            s_assign("class", e_call("__elephc_refl_class", vec![e_call("__elephc_refl_visible_class", vec![e_call("substr", vec![e_var("name"), e_int(0), e_var("at")])])])),
            s_if(
                e_binop(e_var("class"), BinOp::StrictNotEq, e_null()),
                vec![
                    s_assign("entry", e_null_coalesce(e_index(e_call("__elephc_refl_methods", vec![e_var("class")]), e_call("strtolower", vec![e_call("substr", vec![e_var("name"), e_binop(e_var("at"), BinOp::Add, e_int(2))])])), e_null())),
                    s_if(
                        e_binop(e_var("entry"), BinOp::StrictNotEq, e_null()),
                        vec![
                            s_assign("owner", e_call("__elephc_refl_class", vec![e_index(e_var("entry"), e_int(0))])),
                            s_return(e_array(vec![e_call("__elephc_refl_method_record", vec![e_var("owner"), e_index(e_var("entry"), e_int(1))]), e_var("owner"), e_index(e_var("entry"), e_int(1))])),
                        ],
                        vec![],
                        None,
                    ),
                ],
                vec![],
                None,
            ),
            s_return(e_array(vec![e_null(), e_null(), e_neg(e_int(1))])),
        ])
        .build()
}

/// `__elephc_refl_generator_file` — transcribed from the PHP form.
fn decl_fn_elephc_refl_generator_file() -> Stmt {
    function("__elephc_refl_generator_file")
        .param("generator", t_mixed())
        .returns(TypeExpr::Str)
        .body(vec![
            s_return(e_cast(CastType::String, e_call("__elephc_refl_file", vec![e_index(e_call("__elephc_refl_generator_function", vec![e_var("generator")]), e_int(0))]))),
        ])
        .build()
}

/// `ReflectionGenerator` — transcribed from the PHP form.
fn decl_class_reflectiongenerator() -> Stmt {
    class("ReflectionGenerator")
        .final_()
        .protected_prop("__g", t_mixed(), Some(e_null()))
        .method(
            method("__construct")
                .param("generator", t_class("Generator"))
                .body(vec![
                    s_prop_assign(e_this(), "__g", e_var("generator")),
                ]),
        )
        .method(
            method("__clone")
                .private()
                .returns(TypeExpr::Void),
        )
        .method(
            method("__elephc_check")
                .protected()
                .returns(TypeExpr::Void)
                .body(vec![
                    s_if(
                        e_binop(e_call("__elephc_refl_coroutine", vec![e_this_prop("__g"), e_int(0)]), BinOp::StrictEq, e_int(3)),
                        vec![
                            s_throw(e_new("ReflectionException", vec![e_str("Cannot fetch information from a closed Generator")])),
                        ],
                        vec![],
                        None,
                    ),
                ]),
        )
        .method(
            method("getExecutingLine")
                .returns(TypeExpr::Int)
                .body(vec![
                    s_expr(e_method_call(e_this(), "__elephc_check", vec![])),
                    s_return(e_call("__elephc_refl_generator_line", vec![e_this_prop("__g")])),
                ]),
        )
        .method(
            method("getExecutingFile")
                .returns(TypeExpr::Str)
                .body(vec![
                    s_expr(e_method_call(e_this(), "__elephc_check", vec![])),
                    s_return(e_call("__elephc_refl_generator_file", vec![e_this_prop("__g")])),
                ]),
        )
        .method(
            method("getTrace")
                .param_default("options", TypeExpr::Int, e_const("DEBUG_BACKTRACE_PROVIDE_OBJECT"))
                .returns(t_array())
                .body(vec![
                    s_expr(e_method_call(e_this(), "__elephc_check", vec![])),
                    s_assign("out", e_array(vec![])),
                    s_assign("file", e_str("")),
                    s_assign("line", e_int(0)),
                    s_foreach(e_call("__elephc_refl_delegates", vec![e_this_prop("__g")]), Some("i"), "generator", vec![
                        s_assign("frame", e_call("__elephc_refl_generator_frame", vec![e_var("generator"), e_var("options")])),
                        s_assign("entry", e_array(vec![])),
                        s_if(
                            e_binop(e_var("i"), BinOp::Gt, e_int(0)),
                            vec![
                                s_array_assign("entry", e_str("file"), e_var("file")),
                                s_array_assign("entry", e_str("line"), e_var("line")),
                            ],
                            vec![],
                            None,
                        ),
                        s_foreach(e_var("frame"), Some("key"), "value", vec![
                            s_if(
                                e_binop(e_binop(e_var("key"), BinOp::StrictNotEq, e_str("file")), BinOp::And, e_binop(e_var("key"), BinOp::StrictNotEq, e_str("line"))),
                                vec![
                                    s_array_assign("entry", e_var("key"), e_var("value")),
                                ],
                                vec![],
                                None,
                            ),
                        ]),
                        s_if(
                            e_call("isset", vec![e_index(e_var("entry"), e_str("class"))]),
                            vec![
                                s_array_assign("entry", e_str("class"), e_call("__elephc_refl_visible_class", vec![e_index(e_var("entry"), e_str("class"))])),
                            ],
                            vec![],
                            None,
                        ),
                        s_assign("file", e_call("__elephc_refl_generator_file", vec![e_var("generator")])),
                        s_assign("line", e_call("__elephc_refl_generator_line", vec![e_var("generator")])),
                        s_array_push("out", e_var("entry")),
                    ]),
                    s_return(e_call("array_reverse", vec![e_var("out")])),
                ]),
        )
        .method(
            method("getFunction")
                .returns(t_class("ReflectionFunctionAbstract"))
                .body(vec![
                    s_assign("closure", e_call("__elephc_refl_coroutine", vec![e_this_prop("__g"), e_int(3)])),
                    s_if(
                        e_binop(e_var("closure"), BinOp::StrictNotEq, e_null()),
                        vec![
                            s_return(e_new("ReflectionFunction", vec![e_var("closure")])),
                        ],
                        vec![],
                        None,
                    ),
                    s_assign("target", e_call("__elephc_refl_generator_function", vec![e_this_prop("__g")])),
                    s_if(
                        e_binop(e_index(e_var("target"), e_int(1)), BinOp::StrictNotEq, e_null()),
                        vec![
                            s_assign("method", e_call("__elephc_refl_op_alloc", vec![e_str("ReflectionMethod")])),
                            s_expr(e_method_call(e_var("method"), "__elephc_bind", vec![e_array(vec![e_index(e_index(e_var("target"), e_int(1)), e_str("n")), e_index(e_var("target"), e_int(2))])])),
                            s_return(e_var("method")),
                        ],
                        vec![],
                        None,
                    ),
                    s_assign("function", e_call("__elephc_refl_op_alloc", vec![e_str("ReflectionFunction")])),
                    s_expr(e_method_call(e_var("function"), "__elephc_known", vec![e_index(e_var("target"), e_int(0))])),
                    s_return(e_var("function")),
                ]),
        )
        .method(
            method("getThis")
                .returns(t_nullable(t_class("object")))
                .body(vec![
                    s_expr(e_method_call(e_this(), "__elephc_check", vec![])),
                    s_return(e_null_coalesce(e_index(e_call("__elephc_refl_generator_frame", vec![e_this_prop("__g"), e_int(3)]), e_str("object")), e_null())),
                ]),
        )
        .method(
            method("getExecutingGenerator")
                .returns(t_class("Generator"))
                .body(vec![
                    s_expr(e_method_call(e_this(), "__elephc_check", vec![])),
                    s_assign("all", e_call("__elephc_refl_delegates", vec![e_this_prop("__g")])),
                    s_return(e_index(e_var("all"), e_binop(e_call("count", vec![e_var("all")]), BinOp::Sub, e_int(1)))),
                ]),
        )
        .method(
            method("isClosed")
                .returns(TypeExpr::Bool)
                .body(vec![
                    s_return(e_binop(e_call("__elephc_refl_coroutine", vec![e_this_prop("__g"), e_int(0)]), BinOp::StrictEq, e_int(3))),
                ]),
        )
        .build()
}

/// `__elephc_refl_generator_frame` — transcribed from the PHP form.
///
/// The generator's own frame; before it starts, the one its saved arguments describe.
fn decl_fn_elephc_refl_generator_frame() -> Stmt {
    function("__elephc_refl_generator_frame")
        .param("generator", t_mixed())
        .param("options", TypeExpr::Int)
        .returns(t_array())
        .body(vec![
            s_assign("frames", e_call("__elephc_refl_op_trace", vec![e_var("generator"), e_var("options")])),
            s_if(
                e_binop(e_var("frames"), BinOp::StrictNotEq, e_array(vec![])),
                vec![
                    s_return(e_cast(CastType::Array, e_index(e_var("frames"), e_binop(e_call("count", vec![e_var("frames")]), BinOp::Sub, e_int(1))))),
                ],
                vec![],
                None,
            ),
            s_assign("frame", e_array(vec![])),
            s_foreach(e_cast(CastType::Array, e_call("__elephc_refl_coroutine", vec![e_var("generator"), e_int(7)])), Some("key"), "value", vec![
                s_if(
                    e_binop(
                        e_binop(e_binop(e_var("key"), BinOp::StrictNotEq, e_str("object")), BinOp::Or, e_binop(e_var("options"), BinOp::BitAnd, e_int(1))),
                        BinOp::And,
                        e_binop(e_binop(e_var("key"), BinOp::StrictNotEq, e_str("args")), BinOp::Or, e_not(e_binop(e_var("options"), BinOp::BitAnd, e_int(2)))),
                    ),
                    vec![
                        s_array_assign("frame", e_var("key"), e_var("value")),
                    ],
                    vec![],
                    None,
                ),
            ]),
            s_return(e_var("frame")),
        ])
        .build()
}

/// `ReflectionFiber` — transcribed from the PHP form.
fn decl_class_reflectionfiber() -> Stmt {
    class("ReflectionFiber")
        .final_()
        .protected_prop("__g", t_mixed(), Some(e_null()))
        .method(
            method("__construct")
                .param("fiber", t_class("Fiber"))
                .body(vec![
                    s_prop_assign(e_this(), "__g", e_var("fiber")),
                ]),
        )
        .method(
            method("__clone")
                .private()
                .returns(TypeExpr::Void),
        )
        .method(
            method("__elephc_check")
                .protected()
                .returns(TypeExpr::Void)
                .body(vec![
                    s_assign("state", e_call("__elephc_refl_coroutine", vec![e_this_prop("__g"), e_int(0)])),
                    s_if(
                        e_binop(e_binop(e_var("state"), BinOp::StrictEq, e_int(0)), BinOp::Or, e_binop(e_var("state"), BinOp::StrictEq, e_int(3))),
                        vec![
                            s_throw(e_new("Error", vec![e_str("Cannot fetch information from a fiber that has not been started or is terminated")])),
                        ],
                        vec![],
                        None,
                    ),
                ]),
        )
        .method(
            method("getFiber")
                .returns(t_class("Fiber"))
                .body(vec![
                    s_return(e_this_prop("__g")),
                ]),
        )
        .method(
            method("__elephc_site")
                .protected()
                .returns(t_array())
                .body(vec![
                    s_expr(e_method_call(e_this(), "__elephc_check", vec![])),
                    s_if(
                        e_call("__elephc_refl_coroutine", vec![e_this_prop("__g"), e_int(5)]),
                        vec![
                            s_foreach(e_call("__elephc_refl_op_trace", vec![e_this_prop("__g"), e_int(2)]), None, "frame", vec![
                                s_if(
                                    e_call("isset", vec![e_index(e_var("frame"), e_str("line"))]),
                                    vec![
                                        s_return(e_array(vec![e_index(e_var("frame"), e_str("file")), e_index(e_var("frame"), e_str("line"))])),
                                    ],
                                    vec![],
                                    None,
                                ),
                            ]),
                            s_return(e_array(vec![e_null(), e_null()])),
                        ],
                        vec![],
                        None,
                    ),
                    s_assign("site", e_call("__elephc_refl_coroutine", vec![e_this_prop("__g"), e_int(1)])),
                    s_assign("line", e_binop(e_var("site"), BinOp::BitAnd, e_int(4294967295))),
                    s_if(
                        e_binop(e_var("line"), BinOp::StrictEq, e_int(0)),
                        vec![
                            s_return(e_array(vec![e_null(), e_null()])),
                        ],
                        vec![],
                        None,
                    ),
                    s_assign("files", e_call("__elephc_refl_record", vec![e_str("files:")])),
                    s_return(e_array(vec![e_index(e_var("files"), e_binop(e_var("site"), BinOp::ShiftRight, e_int(40))), e_var("line")])),
                ]),
        )
        .method(
            method("getExecutingFile")
                .returns(t_nullable(TypeExpr::Str))
                .body(vec![
                    s_return(e_index(e_method_call(e_this(), "__elephc_site", vec![]), e_int(0))),
                ]),
        )
        .method(
            method("getExecutingLine")
                .returns(t_nullable(TypeExpr::Int))
                .body(vec![
                    s_return(e_index(e_method_call(e_this(), "__elephc_site", vec![]), e_int(1))),
                ]),
        )
        .method(
            method("getCallable")
                .returns(t_class("callable"))
                .body(vec![
                    s_if(
                        e_binop(e_call("__elephc_refl_coroutine", vec![e_this_prop("__g"), e_int(0)]), BinOp::StrictEq, e_int(3)),
                        vec![
                            s_throw(e_new("Error", vec![e_str("Cannot fetch the callable from a fiber that has terminated")])),
                        ],
                        vec![],
                        None,
                    ),
                    s_return(e_call("__elephc_refl_coroutine", vec![e_this_prop("__g"), e_int(3)])),
                ]),
        )
        .method(
            method("getTrace")
                .param_default("options", TypeExpr::Int, e_const("DEBUG_BACKTRACE_PROVIDE_OBJECT"))
                .returns(t_array())
                .body(vec![
                    s_expr(e_method_call(e_this(), "__elephc_check", vec![])),
                    s_assign("trace", e_array(vec![])),
                    s_assign("frames", e_call("__elephc_refl_op_trace", vec![e_this_prop("__g"), e_var("options")])),
                    s_assign("last", e_binop(e_call("count", vec![e_var("frames")]), BinOp::Sub, e_int(1))),
                    s_foreach(e_var("frames"), Some("i"), "frame", vec![
                        s_if(
                            e_binop(e_var("i"), BinOp::StrictEq, e_var("last")),
                            vec![
                                s_assign("entry", e_array(vec![])),
                                s_foreach(e_var("frame"), Some("key"), "value", vec![
                                    s_if(
                                        e_binop(e_binop(e_var("key"), BinOp::StrictNotEq, e_str("file")), BinOp::And, e_binop(e_var("key"), BinOp::StrictNotEq, e_str("line"))),
                                        vec![
                                            s_array_assign("entry", e_var("key"), e_var("value")),
                                        ],
                                        vec![],
                                        None,
                                    ),
                                ]),
                                s_assign("frame", e_var("entry")),
                            ],
                            vec![],
                            None,
                        ),
                        s_array_push("trace", e_var("frame")),
                    ]),
                    s_if(
                        e_call("__elephc_refl_coroutine", vec![e_this_prop("__g"), e_int(5)]),
                        vec![
                            s_return(e_var("trace")),
                        ],
                        vec![],
                        None,
                    ),
                    s_assign("site", e_call("__elephc_refl_coroutine", vec![e_this_prop("__g"), e_int(1)])),
                    s_assign("line", e_binop(e_var("site"), BinOp::BitAnd, e_int(4294967295))),
                    s_assign("method", e_null_coalesce(e_index(e_array(vec![e_str("suspend"), e_str("suspend"), e_str("start"), e_str("resume"), e_str("throw")]), e_binop(e_binop(e_var("site"), BinOp::ShiftRight, e_int(32)), BinOp::BitAnd, e_int(255))), e_str("suspend"))),
                    s_assign("frame", e_array(vec![])),
                    s_if(
                        e_binop(e_var("line"), BinOp::Gt, e_int(0)),
                        vec![
                            s_array_assign("frame", e_str("file"), e_index(e_call("__elephc_refl_record", vec![e_str("files:")]), e_binop(e_var("site"), BinOp::ShiftRight, e_int(40)))),
                            s_array_assign("frame", e_str("line"), e_var("line")),
                        ],
                        vec![],
                        None,
                    ),
                    s_array_assign("frame", e_str("function"), e_var("method")),
                    s_array_assign("frame", e_str("class"), e_str("Fiber")),
                    s_if(
                        e_binop(e_var("method"), BinOp::StrictEq, e_str("suspend")),
                        vec![
                            s_array_assign("frame", e_str("type"), e_str("::")),
                        ],
                        vec![],
                        Some(vec![
                        s_if(
                            e_binop(e_var("options"), BinOp::BitAnd, e_int(1)),
                            vec![
                                s_array_assign("frame", e_str("object"), e_call("__elephc_refl_coroutine", vec![e_this_prop("__g"), e_int(4)])),
                            ],
                            vec![],
                            None,
                        ),
                        s_array_assign("frame", e_str("type"), e_str("->")),
                    ]),
                    ),
                    s_if(
                        e_not(e_binop(e_var("options"), BinOp::BitAnd, e_int(2))),
                        vec![
                            s_array_assign("frame", e_str("args"), e_array(vec![])),
                        ],
                        vec![],
                        None,
                    ),
                    s_assign("out", e_array(vec![e_var("frame")])),
                    s_foreach(e_var("trace"), None, "entry", vec![
                        s_array_push("out", e_var("entry")),
                    ]),
                    s_return(e_var("out")),
                ]),
        )
        .build()
}

/// Builds the whole surface, one declaration per helper above.
pub(crate) fn declarations() -> Program {
    super::ordinary_declarations(|| {
        vec![
            decl_fn_elephc_refl_x_blob(),
            decl_fn_elephc_refl_x_value(),
            decl_fn_elephc_refl_x_get(),
            decl_fn_elephc_refl_x_set(),
            decl_fn_elephc_refl_x_initialized(),
            decl_fn_elephc_refl_x_callable(),
            decl_fn_elephc_refl_op_alloc(),
            decl_fn_elephc_refl_closure(),
            decl_fn_elephc_refl_array(),
            decl_fn_elephc_refl_class_of(),
            decl_fn_elephc_refl_record(),
            decl_fn_elephc_refl_class_key(),
            decl_fn_elephc_refl_class(),
            decl_fn_elephc_refl_need_class(),
            decl_fn_elephc_refl_file(),
            decl_fn_elephc_refl_methods(),
            decl_fn_elephc_refl_properties(),
            decl_fn_elephc_refl_constants(),
            decl_fn_elephc_refl_bases(),
            decl_fn_elephc_refl_add_interfaces(),
            decl_fn_elephc_refl_interfaces(),
            decl_fn_elephc_refl_read(),
            decl_fn_elephc_refl_is_instance(),
            decl_fn_elephc_refl_is_a(),
            decl_fn_elephc_refl_unclonable(),
            decl_fn_elephc_refl_format(),
            decl_fn_elephc_refl_escape(),
            decl_fn_elephc_refl_float(),
            decl_fn_elephc_refl_text(),
            decl_fn_elephc_refl_type_name(),
            decl_fn_elephc_refl_visibility(),
            decl_fn_elephc_refl_indent_doc(),
            decl_class_reflection(),
            decl_fn_elephc_refl_type(),
            decl_fn_elephc_refl_type_members(),
            decl_fn_elephc_refl_dump_type(),
            decl_class_reflectiontype(),
            decl_class_reflectionnamedtype(),
            decl_class_reflectionuniontype(),
            decl_class_reflectionintersectiontype(),
            decl_fn_elephc_refl_attributes(),
            decl_fn_elephc_refl_class_attributes(),
            decl_fn_elephc_refl_attribute_owner(),
            decl_fn_elephc_refl_targets(),
            decl_class_reflectionattribute(),
            decl_fn_elephc_refl_attribute_flags(),
            decl_fn_elephc_refl_constructor(),
            decl_fn_elephc_refl_parameter_text(),
            decl_fn_elephc_refl_internal_default(),
            decl_fn_elephc_refl_function_text(),
            decl_fn_elephc_refl_prototype(),
            decl_fn_elephc_refl_trace_arg(),
            decl_fn_elephc_refl_relative(),
            decl_fn_elephc_refl_has_type(),
            decl_fn_elephc_refl_weak(),
            decl_fn_elephc_refl_ignore_args(),
            decl_fn_elephc_refl_refuse_call(),
            decl_fn_elephc_refl_bind(),
            decl_class_reflectionfunctionabstract(),
            decl_fn_elephc_refl_run_compare(),
            decl_fn_elephc_refl_run_order(),
            decl_fn_elephc_refl_run_reordered(),
            decl_fn_elephc_refl_run_ordered(),
            decl_fn_elephc_refl_run_sort(),
            decl_fn_elephc_refl_run_rsort(),
            decl_fn_elephc_refl_run_asort(),
            decl_fn_elephc_refl_run_arsort(),
            decl_fn_elephc_refl_run_ksort(),
            decl_fn_elephc_refl_run_krsort(),
            decl_fn_elephc_refl_run_usort(),
            decl_fn_elephc_refl_run_uasort(),
            decl_fn_elephc_refl_run_uksort(),
            decl_fn_elephc_refl_run_natsort(),
            decl_fn_elephc_refl_run_natcasesort(),
            decl_fn_elephc_refl_run_shuffle(),
            decl_fn_elephc_refl_run_array_pop(),
            decl_fn_elephc_refl_run_array_shift(),
            decl_fn_elephc_refl_run_array_push(),
            decl_fn_elephc_refl_run_array_unshift(),
            decl_fn_elephc_refl_run_count(),
            decl_fn_elephc_refl_run_max(),
            decl_fn_elephc_refl_run_min(),
            decl_fn_elephc_refl_run_extreme(),
            decl_fn_elephc_refl_run(),
            decl_class_reflectionfunction(),
            decl_class_reflectionmethod(),
            decl_fn_elephc_refl_parameter_owner(),
            decl_class_reflectionparameter(),
            decl_fn_elephc_refl_op_closure(),
            decl_fn_elephc_refl_closure_part(),
            decl_fn_elephc_refl_closure_target(),
            decl_fn_elephc_refl_closure_record(),
            decl_fn_elephc_refl_method_target(),
            decl_fn_elephc_refl_magic_target(),
            decl_fn_elephc_refl_closure_captures(),
            decl_fn_elephc_refl_closure_this(),
            decl_fn_elephc_refl_method_record(),
            decl_fn_elephc_refl_closure_invoke(),
            decl_fn_elephc_refl_arg(),
            decl_fn_elephc_refl_given(),
            decl_fn_elephc_refl_property_text(),
            decl_class_reflectionproperty(),
            decl_fn_elephc_refl_read_dynamic(),
            decl_fn_elephc_refl_has_dynamic(),
            decl_fn_elephc_refl_property_exists(),
            decl_fn_elephc_refl_dynamic(),
            decl_stmt_bootstrap_1(),
            decl_fn_elephc_refl_constant_value(),
            decl_fn_elephc_refl_constant_text(),
            decl_fn_elephc_refl_case_text(),
            decl_class_reflectionclassconstant(),
            decl_class_reflectionenumunitcase(),
            decl_class_reflectionenumbackedcase(),
            decl_fn_elephc_refl_no_lazy(),
            decl_class_reflectionclass(),
            decl_fn_elephc_refl_is_hooked(),
            decl_fn_elephc_refl_make_class(),
            decl_fn_elephc_refl_is_abstract(),
            decl_fn_elephc_refl_refuse_instance(),
            decl_fn_elephc_refl_instance(),
            decl_fn_elephc_refl_deprecated(),
            decl_class_reflectionobject(),
            decl_class_reflectionenum(),
            decl_class_reflectionextension(),
            decl_class_reflectionzendextension(),
            decl_fn_elephc_refl_global_text(),
            decl_class_reflectionconstant(),
            decl_fn_elephc_refl_op_from(),
            decl_fn_elephc_refl_op_place(),
            decl_fn_elephc_refl_op_reference(),
            decl_fn_elephc_refl_reference(),
            decl_class_reflectionreference(),
            decl_fn_elephc_refl_op_coroutine(),
            decl_fn_elephc_refl_op_trace(),
            decl_fn_elephc_refl_coroutine(),
            decl_fn_elephc_refl_delegates(),
            decl_fn_elephc_refl_generator_line(),
            decl_fn_elephc_refl_visible_class(),
            decl_fn_elephc_refl_generator_function(),
            decl_fn_elephc_refl_generator_file(),
            decl_class_reflectiongenerator(),
            decl_fn_elephc_refl_generator_frame(),
            decl_class_reflectionfiber(),
        ]
    })
}
