//! Purpose:
//! Rust AST builders for the life cycle of lazy objects and the reflector methods that drive it.
//!
//! Called from:
//! - `crate::reflection_prelude::lazy::install()`.
//!
//! Key details:
//! - Generated from `tests/fixtures/preludes/reflection_lazy.php`, the commented PHP form, with
//!   `synthetic_class::transcribe`; no PHP text is parsed here. A unit test keeps both equal.

use crate::parser::ast::*;
use crate::synthetic_class::*;

/// Builds `__ElephcLazyState`.
fn decl_class_elephclazystate() -> Stmt {
    class("__ElephcLazyState")
        .final_()
        .static_prop("rows", t_array(), Some(e_array(vec![])))
        .prop("initializer", t_mixed(), Some(e_null()))
        .prop("proxy", TypeExpr::Bool, Some(e_bool(false)))
        .prop("options", TypeExpr::Int, Some(e_int(0)))
        .prop("skipped", t_array(), Some(e_array(vec![])))
        .build()
}

/// Builds `__elephc_refl_op_lazy_word`.
fn decl_fn_elephc_refl_op_lazy_word() -> Stmt {
    function("__elephc_refl_op_lazy_word")
        .param("address", TypeExpr::Int)
        .param("value", TypeExpr::Int)
        .param("mode", TypeExpr::Int)
        .keep_unread_params()
        .returns(TypeExpr::Int)
        .body(vec![
            s_return(e_int(0)),
        ])
        .build()
}

/// Builds `__elephc_refl_op_lazy_part`.
fn decl_fn_elephc_refl_op_lazy_part() -> Stmt {
    function("__elephc_refl_op_lazy_part")
        .param("a", t_mixed())
        .param("b", t_mixed())
        .param("selector", TypeExpr::Int)
        .keep_unread_params()
        .returns(t_mixed())
        .body(vec![
            s_return(e_null()),
        ])
        .build()
}

/// Builds `__elephc_refl_op_blank`.
fn decl_fn_elephc_refl_op_blank() -> Stmt {
    function("__elephc_refl_op_blank")
        .param("class", TypeExpr::Str)
        .keep_unread_params()
        .returns(t_mixed())
        .body(vec![
            s_return(e_null()),
        ])
        .build()
}

/// Builds `__elephc_lazy_address`.
fn decl_fn_elephc_lazy_address() -> Stmt {
    function("__elephc_lazy_address")
        .param("object", t_mixed())
        .returns(TypeExpr::Int)
        .body(vec![
            s_return(e_cast(CastType::Int, e_call("__elephc_refl_op_lazy_part", vec![e_var("object"), e_null(), e_int(0)]))),
        ])
        .build()
}

/// Builds `__elephc_lazy_bits`.
fn decl_fn_elephc_lazy_bits() -> Stmt {
    function("__elephc_lazy_bits")
        .param("address", TypeExpr::Int)
        .returns(TypeExpr::Int)
        .body(vec![
            s_return(e_binop(e_call("__elephc_refl_op_lazy_word", vec![e_binop(e_var("address"), BinOp::Sub, e_int(8)), e_int(0), e_int(0)]), BinOp::BitAnd, e_int(61440))),
        ])
        .build()
}

/// Builds `__elephc_lazy_delegates`.
fn decl_fn_elephc_lazy_delegates() -> Stmt {
    function("__elephc_lazy_delegates")
        .param("address", TypeExpr::Int)
        .returns(TypeExpr::Bool)
        .body(vec![
            s_return(e_binop(e_binop(e_call("__elephc_lazy_bits", vec![e_var("address")]), BinOp::BitAnd, e_int(12288)), BinOp::StrictEq, e_int(12288))),
        ])
        .build()
}

/// Builds `__elephc_lazy_mark`.
fn decl_fn_elephc_lazy_mark() -> Stmt {
    function("__elephc_lazy_mark")
        .param("address", TypeExpr::Int)
        .param("clear", TypeExpr::Int)
        .param("set", TypeExpr::Int)
        .returns(TypeExpr::Void)
        .body(vec![
            s_assign("word", e_call("__elephc_refl_op_lazy_word", vec![e_binop(e_var("address"), BinOp::Sub, e_int(8)), e_int(0), e_int(0)])),
            s_expr(e_call("__elephc_refl_op_lazy_word", vec![e_binop(e_var("address"), BinOp::Sub, e_int(8)), e_binop(e_binop(e_var("word"), BinOp::BitAnd, e_binop(e_neg(e_int(1)), BinOp::BitXor, e_var("clear"))), BinOp::BitOr, e_var("set")), e_int(1)])),
        ])
        .build()
}

/// Builds `__elephc_lazy_slot`.
fn decl_fn_elephc_lazy_slot() -> Stmt {
    function("__elephc_lazy_slot")
        .param("address", TypeExpr::Int)
        .returns(TypeExpr::Int)
        .body(vec![
            s_return(e_binop(e_var("address"), BinOp::Add, e_call("__elephc_refl_op_lazy_word", vec![e_call("__elephc_refl_op_lazy_word", vec![e_var("address"), e_int(0), e_int(0)]), e_int(0), e_int(3)]))),
        ])
        .build()
}

/// Builds `__elephc_lazy_rows`.
fn decl_fn_elephc_lazy_rows() -> Stmt {
    function("__elephc_lazy_rows")
        .param("id", TypeExpr::Int)
        .returns(t_mixed())
        .body(vec![
            s_if(
                e_call("isset", vec![e_index(e_static_prop("__ElephcLazyState", "rows"), e_var("id"))]),
                vec![
                    s_return(e_index(e_static_prop("__ElephcLazyState", "rows"), e_var("id"))),
                ],
                vec![],
                None,
            ),
            s_assign("rows", e_array(vec![])),
            s_assign("table", e_call("__elephc_refl_op_lazy_word", vec![e_var("id"), e_int(0), e_int(2)])),
            s_assign("count", e_call("__elephc_refl_op_lazy_word", vec![e_var("table"), e_int(0), e_int(0)])),
            s_for(Some(s_assign("i", e_int(0))), Some(e_binop(e_var("i"), BinOp::Lt, e_var("count"))), Some(s_expr(e_post_inc("i"))), vec![
                s_assign("row", e_binop(e_binop(e_var("table"), BinOp::Add, e_int(8)), BinOp::Add, e_binop(e_int(32), BinOp::Mul, e_var("i")))),
                s_assign("name", e_cast(CastType::String, e_call("__elephc_refl_op_lazy_part", vec![e_call("__elephc_refl_op_lazy_word", vec![e_var("row"), e_int(0), e_int(0)]), e_call("__elephc_refl_op_lazy_word", vec![e_binop(e_var("row"), BinOp::Add, e_int(8)), e_int(0), e_int(0)]), e_int(2)]))),
                s_array_assign("rows", e_var("i"), e_array(vec![e_var("name"), e_call("__elephc_refl_op_lazy_word", vec![e_binop(e_var("row"), BinOp::Add, e_int(16)), e_int(0), e_int(0)]), e_call("__elephc_refl_op_lazy_word", vec![e_binop(e_var("row"), BinOp::Add, e_int(24)), e_int(0), e_int(0)])])),
            ]),
            s_static_prop_array_assign("__ElephcLazyState", "rows", e_var("id"), e_var("rows")),
            s_return(e_var("rows")),
        ])
        .build()
}

/// Builds `__elephc_lazy_undef`.
fn decl_fn_elephc_lazy_undef() -> Stmt {
    function("__elephc_lazy_undef")
        .param("address", TypeExpr::Int)
        .param("offset", TypeExpr::Int)
        .param("flags", TypeExpr::Int)
        .returns(TypeExpr::Bool)
        .body(vec![
            s_assign("slot", e_ternary(e_binop(e_var("flags"), BinOp::BitAnd, e_int(256)), e_call("__elephc_refl_op_lazy_word", vec![e_binop(e_var("address"), BinOp::Add, e_var("offset")), e_int(0), e_int(0)]), e_binop(e_binop(e_var("address"), BinOp::Add, e_var("offset")), BinOp::Add, e_int(8)))),
            s_return(e_binop(e_call("__elephc_refl_op_lazy_word", vec![e_var("slot"), e_int(0), e_int(0)]), BinOp::StrictEq, e_int(9223372036854775805))),
        ])
        .build()
}

/// Builds `__elephc_lazy_swap`.
fn decl_fn_elephc_lazy_swap() -> Stmt {
    function("__elephc_lazy_swap")
        .param("a", TypeExpr::Int)
        .param("b", TypeExpr::Int)
        .returns(TypeExpr::Void)
        .body(vec![
            s_assign("word", e_call("__elephc_refl_op_lazy_word", vec![e_var("a"), e_int(0), e_int(0)])),
            s_expr(e_call("__elephc_refl_op_lazy_word", vec![e_var("a"), e_call("__elephc_refl_op_lazy_word", vec![e_var("b"), e_int(0), e_int(0)]), e_int(1)])),
            s_expr(e_call("__elephc_refl_op_lazy_word", vec![e_var("b"), e_var("word"), e_int(1)])),
        ])
        .build()
}

/// Builds `__elephc_lazy_fill`.
fn decl_fn_elephc_lazy_fill() -> Stmt {
    function("__elephc_lazy_fill")
        .param("object", t_mixed())
        .param("address", TypeExpr::Int)
        .param("skipped", t_mixed())
        .returns(TypeExpr::Void)
        .body(vec![
            s_assign("defaults", e_call("__elephc_refl_op_alloc", vec![e_call("get_class", vec![e_var("object")])])),
            s_assign("from", e_call("__elephc_lazy_address", vec![e_var("defaults")])),
            s_expr(e_call("__elephc_lazy_mark", vec![e_var("from"), e_int(0), e_int(16384)])),
            s_foreach(e_call("__elephc_lazy_rows", vec![e_call("__elephc_refl_op_lazy_word", vec![e_var("address"), e_int(0), e_int(0)])]), Some("i"), "row", vec![
                s_if(
                    e_binop(e_not(e_call("isset", vec![e_index(e_var("skipped"), e_var("i"))])), BinOp::And, e_call("__elephc_lazy_undef", vec![e_var("address"), e_index(e_var("row"), e_int(1)), e_index(e_var("row"), e_int(2))])),
                    vec![
                        s_expr(e_call("__elephc_lazy_swap", vec![e_binop(e_var("address"), BinOp::Add, e_index(e_var("row"), e_int(1))), e_binop(e_var("from"), BinOp::Add, e_index(e_var("row"), e_int(1)))])),
                        s_expr(e_call("__elephc_lazy_swap", vec![e_binop(e_binop(e_var("address"), BinOp::Add, e_index(e_var("row"), e_int(1))), BinOp::Add, e_int(8)), e_binop(e_binop(e_var("from"), BinOp::Add, e_index(e_var("row"), e_int(1))), BinOp::Add, e_int(8))])),
                    ],
                    vec![],
                    None,
                ),
            ]),
        ])
        .build()
}

/// Builds `__elephc_lazy_strip`.
fn decl_fn_elephc_lazy_strip() -> Stmt {
    function("__elephc_lazy_strip")
        .param("object", t_mixed())
        .param("address", TypeExpr::Int)
        .param("kept", t_mixed())
        .returns(TypeExpr::Void)
        .body(vec![
            s_assign("blank", e_call("__elephc_refl_op_blank", vec![e_call("get_class", vec![e_var("object")])])),
            s_assign("to", e_call("__elephc_lazy_address", vec![e_var("blank")])),
            s_expr(e_call("__elephc_lazy_mark", vec![e_var("to"), e_int(0), e_int(16384)])),
            s_foreach(e_call("__elephc_lazy_rows", vec![e_call("__elephc_refl_op_lazy_word", vec![e_var("address"), e_int(0), e_int(0)])]), Some("i"), "row", vec![
                s_if(
                    e_binop(e_not(e_call("isset", vec![e_index(e_var("kept"), e_var("i"))])), BinOp::And, e_not(e_call("__elephc_lazy_undef", vec![e_var("address"), e_index(e_var("row"), e_int(1)), e_index(e_var("row"), e_int(2))]))),
                    vec![
                        s_expr(e_call("__elephc_lazy_swap", vec![e_binop(e_var("address"), BinOp::Add, e_index(e_var("row"), e_int(1))), e_binop(e_var("to"), BinOp::Add, e_index(e_var("row"), e_int(1)))])),
                        s_expr(e_call("__elephc_lazy_swap", vec![e_binop(e_binop(e_var("address"), BinOp::Add, e_index(e_var("row"), e_int(1))), BinOp::Add, e_int(8)), e_binop(e_binop(e_var("to"), BinOp::Add, e_index(e_var("row"), e_int(1))), BinOp::Add, e_int(8))])),
                    ],
                    vec![],
                    None,
                ),
            ]),
            s_expr(e_call("__elephc_lazy_swap", vec![e_call("__elephc_lazy_slot", vec![e_var("address")]), e_call("__elephc_lazy_slot", vec![e_var("to")])])),
        ])
        .build()
}

/// Builds `__elephc_lazy_entry`.
fn decl_fn_elephc_lazy_entry() -> Stmt {
    function("__elephc_lazy_entry")
        .param("class", t_mixed())
        .param("name", TypeExpr::Str)
        .returns(t_array())
        .body(vec![
            s_if(
                e_binop(e_index(e_var("name"), e_int(0)), BinOp::StrictNotEq, e_str("\0")),
                vec![
                    s_assign("entry", e_index(e_call("__elephc_refl_properties", vec![e_var("class")]), e_var("name"))),
                    s_return(e_array(vec![e_call("__elephc_refl_class", vec![e_index(e_var("entry"), e_int(0))]), e_index(e_var("entry"), e_int(1))])),
                ],
                vec![],
                None,
            ),
            s_assign("end", e_cast(CastType::Int, e_call("strpos", vec![e_var("name"), e_str("\0"), e_int(1)]))),
            s_assign("owner", e_call("substr", vec![e_var("name"), e_int(1), e_binop(e_var("end"), BinOp::Sub, e_int(1))])),
            s_assign("name", e_call("substr", vec![e_var("name"), e_binop(e_var("end"), BinOp::Add, e_int(1))])),
            s_if(
                e_binop(e_var("owner"), BinOp::StrictEq, e_str("*")),
                vec![
                    s_assign("entry", e_index(e_call("__elephc_refl_properties", vec![e_var("class")]), e_var("name"))),
                    s_return(e_array(vec![e_call("__elephc_refl_class", vec![e_index(e_var("entry"), e_int(0))]), e_index(e_var("entry"), e_int(1))])),
                ],
                vec![],
                None,
            ),
            s_assign("class", e_call("__elephc_refl_class", vec![e_var("owner")])),
            s_foreach(e_index(e_var("class"), e_str("p")), Some("i"), "p", vec![
                s_if(
                    e_binop(e_index(e_var("p"), e_str("n")), BinOp::StrictEq, e_var("name")),
                    vec![
                        s_return(e_array(vec![e_var("class"), e_var("i")])),
                    ],
                    vec![],
                    None,
                ),
            ]),
            s_return(e_array(vec![e_var("class"), e_neg(e_int(1))])),
        ])
        .build()
}

/// Builds `__elephc_lazy_row_of`.
fn decl_fn_elephc_lazy_row_of() -> Stmt {
    function("__elephc_lazy_row_of")
        .param("id", TypeExpr::Int)
        .param("class", t_mixed())
        .param("p", t_mixed())
        .returns(TypeExpr::Int)
        .body(vec![
            s_assign("name", e_index(e_var("p"), e_str("n"))),
            s_if(
                e_binop(e_index(e_var("p"), e_str("flags")), BinOp::BitAnd, e_int(4)),
                vec![
                    s_assign("name", e_binop(e_binop(e_binop(e_str("\0"), BinOp::Concat, e_index(e_var("class"), e_str("n"))), BinOp::Concat, e_str("\0")), BinOp::Concat, e_var("name"))),
                ],
                vec![
                (e_binop(e_index(e_var("p"), e_str("flags")), BinOp::BitAnd, e_int(2)), vec![
                    s_assign("name", e_binop(e_str("\0*\0"), BinOp::Concat, e_var("name"))),
                ]),
            ],
                None,
            ),
            s_foreach(e_call("__elephc_lazy_rows", vec![e_var("id")]), Some("i"), "row", vec![
                s_if(
                    e_binop(e_index(e_var("row"), e_int(0)), BinOp::StrictEq, e_var("name")),
                    vec![
                        s_return(e_var("i")),
                    ],
                    vec![],
                    None,
                ),
            ]),
            s_return(e_neg(e_int(1))),
        ])
        .build()
}

/// Builds `__elephc_lazy_virtual`.
fn decl_fn_elephc_lazy_virtual() -> Stmt {
    function("__elephc_lazy_virtual")
        .param("class", t_mixed())
        .param("name", TypeExpr::Str)
        .returns(TypeExpr::Bool)
        .body(vec![
            s_assign("entry", e_call("__elephc_lazy_entry", vec![e_var("class"), e_var("name")])),
            s_return(e_binop(e_binop(e_index(e_var("entry"), e_int(1)), BinOp::GtEq, e_int(0)), BinOp::And, e_binop(e_binop(e_index(e_index(e_index(e_index(e_var("entry"), e_int(0)), e_str("p")), e_index(e_var("entry"), e_int(1))), e_str("flags")), BinOp::BitAnd, e_int(512)), BinOp::StrictNotEq, e_int(0)))),
        ])
        .build()
}

/// Builds `__elephc_lazy_left`.
fn decl_fn_elephc_lazy_left() -> Stmt {
    function("__elephc_lazy_left")
        .param("object", t_mixed())
        .param("address", TypeExpr::Int)
        .param("skipped", t_mixed())
        .returns(TypeExpr::Int)
        .body(vec![
            s_assign("left", e_int(0)),
            s_assign("class", e_call("__elephc_refl_class", vec![e_call("get_class", vec![e_var("object")])])),
            s_foreach(e_call("__elephc_lazy_rows", vec![e_call("__elephc_refl_op_lazy_word", vec![e_var("address"), e_int(0), e_int(0)])]), Some("i"), "row", vec![
                s_if(
                    e_binop(e_not(e_call("isset", vec![e_index(e_var("skipped"), e_var("i"))])), BinOp::And, e_not(e_call("__elephc_lazy_virtual", vec![e_var("class"), e_index(e_var("row"), e_int(0))]))),
                    vec![
                        s_expr(e_post_inc("left")),
                    ],
                    vec![],
                    None,
                ),
            ]),
            s_return(e_var("left")),
        ])
        .build()
}

/// Builds `__elephc_lazy_init_ghost`.
fn decl_fn_elephc_lazy_init_ghost() -> Stmt {
    function("__elephc_lazy_init_ghost")
        .param("object", t_mixed())
        .param("address", TypeExpr::Int)
        .param("state", t_mixed())
        .returns(TypeExpr::Void)
        .body(vec![
            s_assign("slot", e_call("__elephc_lazy_slot", vec![e_var("address")])),
            s_assign("class", e_call("__elephc_refl_class", vec![e_call("get_class", vec![e_var("object")])])),
            s_assign("rows", e_call("__elephc_lazy_rows", vec![e_call("__elephc_refl_op_lazy_word", vec![e_var("address"), e_int(0), e_int(0)])])),
            s_assign("saved", e_array(vec![])),
            s_foreach(e_prop(e_var("state"), "skipped"), Some("i"), "_", vec![
                s_if(
                    e_not(e_call("__elephc_lazy_undef", vec![e_var("address"), e_index(e_index(e_var("rows"), e_var("i")), e_int(1)), e_index(e_index(e_var("rows"), e_var("i")), e_int(2))])),
                    vec![
                        s_assign("entry", e_call("__elephc_lazy_entry", vec![e_var("class"), e_index(e_index(e_var("rows"), e_var("i")), e_int(0))])),
                        s_array_push("saved", e_array(vec![e_index(e_index(e_var("entry"), e_int(0)), e_str("id")), e_binop(e_neg(e_int(1)), BinOp::Sub, e_index(e_var("entry"), e_int(1))), e_index(e_index(e_index(e_var("entry"), e_int(0)), e_str("p")), e_index(e_var("entry"), e_int(1))), e_var("i")])),
                    ],
                    vec![],
                    None,
                ),
            ]),
            s_foreach(e_var("saved"), Some("k"), "entry", vec![
                s_assign("hooked", e_binop(e_call("isset", vec![e_index(e_index(e_var("entry"), e_int(2)), e_str("get"))]), BinOp::Or, e_call("isset", vec![e_index(e_index(e_var("entry"), e_int(2)), e_str("set"))]))),
                s_nested_array_assign(e_index(e_index(e_var("saved"), e_var("k")), e_int(1)), e_ternary(e_var("hooked"), e_index(e_var("entry"), e_int(1)), e_binop(e_neg(e_int(1)), BinOp::Sub, e_index(e_var("entry"), e_int(1))))),
                s_nested_array_assign(e_index(e_index(e_var("saved"), e_var("k")), e_int(2)), e_call("__elephc_refl_x_get", vec![e_index(e_var("entry"), e_int(0)), e_index(e_index(e_var("saved"), e_var("k")), e_int(1)), e_var("object")])),
            ]),
            s_expr(e_call("__elephc_lazy_fill", vec![e_var("object"), e_var("address"), e_prop(e_var("state"), "skipped")])),
            s_expr(e_call("__elephc_refl_op_lazy_part", vec![e_var("slot"), e_null(), e_int(6)])),
            s_expr(e_call("__elephc_lazy_mark", vec![e_var("address"), e_int(24576), e_int(4096)])),
            s_try(vec![
                s_assign("initializer", e_prop(e_var("state"), "initializer")),
                s_if(
                    e_binop(e_closure_call("initializer", vec![e_var("object")]), BinOp::StrictNotEq, e_null()),
                    vec![
                        s_throw(e_new("TypeError", vec![e_str("Lazy object initializer must return NULL or no value")])),
                    ],
                    vec![],
                    None,
                ),
            ], vec![
                (vec!["Throwable"], Some("e"), vec![
                    s_expr(e_call("__elephc_lazy_strip", vec![e_var("object"), e_var("address"), e_array(vec![])])),
                    s_foreach(e_var("saved"), None, "entry", vec![
                        s_expr(e_call("__elephc_refl_x_set", vec![e_index(e_var("entry"), e_int(0)), e_index(e_var("entry"), e_int(1)), e_var("object"), e_index(e_var("entry"), e_int(2))])),
                    ]),
                    s_expr(e_call("__elephc_refl_op_lazy_part", vec![e_var("slot"), e_var("state"), e_int(5)])),
                    s_expr(e_call("__elephc_lazy_mark", vec![e_var("address"), e_int(4096), e_int(24576)])),
                    s_throw(e_var("e")),
                ]),
            ], None),
            s_expr(e_call("__elephc_lazy_mark", vec![e_var("address"), e_int(4096), e_int(0)])),
        ])
        .build()
}

/// Builds `__elephc_lazy_compatible`.
fn decl_fn_elephc_lazy_compatible() -> Stmt {
    function("__elephc_lazy_compatible")
        .param("real", t_mixed())
        .param("class", t_mixed())
        .returns(TypeExpr::Bool)
        .body(vec![
            s_assign("name", e_call("get_class", vec![e_var("real")])),
            s_if(
                e_binop(e_var("name"), BinOp::StrictEq, e_index(e_var("class"), e_str("n"))),
                vec![
                    s_return(e_bool(true)),
                ],
                vec![],
                None,
            ),
            s_if(
                e_not(e_call("is_a", vec![e_index(e_var("class"), e_str("n")), e_var("name"), e_bool(true)])),
                vec![
                    s_return(e_bool(false)),
                ],
                vec![],
                None,
            ),
            s_assign("other", e_call("__elephc_refl_class", vec![e_var("name")])),
            s_if(
                e_binop(e_call("count", vec![e_call("__elephc_refl_properties", vec![e_var("class")])]), BinOp::StrictNotEq, e_call("count", vec![e_call("__elephc_refl_properties", vec![e_var("other")])])),
                vec![
                    s_return(e_bool(false)),
                ],
                vec![],
                None,
            ),
            s_assign("mine", e_call("__elephc_refl_methods", vec![e_var("class")])),
            s_assign("theirs", e_call("__elephc_refl_methods", vec![e_var("other")])),
            s_return(e_binop(e_binop(e_null_coalesce(e_index(e_index(e_var("mine"), e_str("__destruct")), e_int(0)), e_null()), BinOp::StrictEq, e_null_coalesce(e_index(e_index(e_var("theirs"), e_str("__destruct")), e_int(0)), e_null())), BinOp::And, e_binop(e_null_coalesce(e_index(e_index(e_var("mine"), e_str("__clone")), e_int(0)), e_null()), BinOp::StrictEq, e_null_coalesce(e_index(e_index(e_var("theirs"), e_str("__clone")), e_int(0)), e_null())))),
        ])
        .build()
}

/// Builds `__elephc_lazy_init_proxy`.
fn decl_fn_elephc_lazy_init_proxy() -> Stmt {
    function("__elephc_lazy_init_proxy")
        .param("object", t_mixed())
        .param("address", TypeExpr::Int)
        .param("state", t_mixed())
        .returns(TypeExpr::Void)
        .body(vec![
            s_assign("slot", e_call("__elephc_lazy_slot", vec![e_var("address")])),
            s_assign("class", e_call("__elephc_refl_class", vec![e_call("get_class", vec![e_var("object")])])),
            s_expr(e_call("__elephc_refl_op_lazy_part", vec![e_var("slot"), e_null(), e_int(6)])),
            s_expr(e_call("__elephc_lazy_mark", vec![e_var("address"), e_int(57344), e_int(4096)])),
            s_try(vec![
                s_assign("factory", e_prop(e_var("state"), "initializer")),
                s_assign("real", e_closure_call("factory", vec![e_var("object")])),
                s_if(
                    e_not(e_call("is_object", vec![e_var("real")])),
                    vec![
                        s_throw(e_new("TypeError", vec![e_binop(e_binop(e_binop(e_binop(e_str("Lazy proxy factory must return an instance of a class compatible with "), BinOp::Concat, e_index(e_var("class"), e_str("n"))), BinOp::Concat, e_str(", ")), BinOp::Concat, e_call("__elephc_refl_given", vec![e_var("real")])), BinOp::Concat, e_str(" returned"))])),
                    ],
                    vec![],
                    None,
                ),
                s_if(
                    e_not(e_call("__elephc_lazy_compatible", vec![e_var("real"), e_var("class")])),
                    vec![
                        s_throw(e_new("TypeError", vec![e_binop(e_binop(e_binop(e_binop(e_str("The real instance class "), BinOp::Concat, e_call("get_class", vec![e_var("real")])), BinOp::Concat, e_str(" is not compatible with the proxy class ")), BinOp::Concat, e_index(e_var("class"), e_str("n"))), BinOp::Concat, e_str(". The proxy must be a instance of the same class as the real instance, or a sub-class with no additional properties, and no overrides of the __destructor or __clone methods."))])),
                    ],
                    vec![],
                    None,
                ),
                s_if(
                    e_binop(e_binop(e_var("real"), BinOp::StrictEq, e_var("object")), BinOp::Or, e_binop(e_call("__elephc_lazy_bits", vec![e_call("__elephc_lazy_address", vec![e_var("real")])]), BinOp::BitAnd, e_int(8192))),
                    vec![
                        s_throw(e_new("Error", vec![e_str("Lazy proxy factory must return a non-lazy object")])),
                    ],
                    vec![],
                    None,
                ),
            ], vec![
                (vec!["Throwable"], Some("e"), vec![
                    s_expr(e_call("__elephc_refl_op_lazy_part", vec![e_var("slot"), e_var("state"), e_int(5)])),
                    s_expr(e_call("__elephc_lazy_mark", vec![e_var("address"), e_int(4096), e_int(57344)])),
                    s_throw(e_var("e")),
                ]),
            ], None),
            s_expr(e_call("__elephc_lazy_strip", vec![e_var("object"), e_var("address"), e_array(vec![])])),
            s_expr(e_call("__elephc_refl_op_lazy_part", vec![e_var("slot"), e_var("real"), e_int(13)])),
            s_expr(e_call("__elephc_lazy_mark", vec![e_var("address"), e_int(0), e_int(61440)])),
        ])
        .build()
}

/// Builds `__elephc_lazy_init`.
fn decl_fn_elephc_lazy_init() -> Stmt {
    function("__elephc_lazy_init")
        .param("object", t_mixed())
        .returns(t_mixed())
        .body(vec![
            s_assign("address", e_call("__elephc_lazy_address", vec![e_var("object")])),
            s_if(
                e_not(e_binop(e_call("__elephc_lazy_bits", vec![e_var("address")]), BinOp::BitAnd, e_int(8192))),
                vec![
                    s_return(e_var("object")),
                ],
                vec![],
                None,
            ),
            s_assign("slot", e_call("__elephc_lazy_slot", vec![e_var("address")])),
            s_if(
                e_call("__elephc_lazy_delegates", vec![e_var("address")]),
                vec![
                    s_return(e_call("__elephc_lazy_init", vec![e_call("__elephc_refl_op_lazy_part", vec![e_var("slot"), e_null(), e_int(12)])])),
                ],
                vec![],
                None,
            ),
            s_assign("state", e_call("__elephc_refl_op_lazy_part", vec![e_var("slot"), e_null(), e_int(4)])),
            s_if(
                e_not(e_prop(e_var("state"), "proxy")),
                vec![
                    s_expr(e_call("__elephc_lazy_init_ghost", vec![e_var("object"), e_var("address"), e_var("state")])),
                    s_return(e_var("object")),
                ],
                vec![],
                None,
            ),
            s_expr(e_call("__elephc_lazy_init_proxy", vec![e_var("object"), e_var("address"), e_var("state")])),
            s_return(e_call("__elephc_refl_op_lazy_part", vec![e_var("slot"), e_null(), e_int(12)])),
        ])
        .build()
}

/// Builds `__elephc_lazy_cloned`.
fn decl_fn_elephc_lazy_cloned() -> Stmt {
    function("__elephc_lazy_cloned")
        .param("object", t_mixed())
        .returns(t_mixed())
        .body(vec![
            s_return(e_ternary(e_call("is_object", vec![e_var("object")]), e_call("__elephc_lazy_init", vec![e_var("object")]), e_var("object"))),
        ])
        .build()
}

/// Builds `__elephc_lazy_shells`.
fn decl_fn_elephc_lazy_shells() -> Stmt {
    function("__elephc_lazy_shells")
        .param("object", t_mixed())
        .returns(t_array())
        .body(vec![
            s_assign("shells", e_array(vec![])),
            s_if(
                e_call("is_object", vec![e_var("object")]),
                vec![
                    s_expr(e_call("__elephc_lazy_init", vec![e_var("object")])),
                    s_assign("address", e_call("__elephc_lazy_address", vec![e_var("object")])),
                    s_while(e_call("__elephc_lazy_delegates", vec![e_var("address")]), vec![
                        s_array_push("shells", e_call("__elephc_refl_op_blank", vec![e_call("get_class", vec![e_var("object")])])),
                        s_assign("object", e_call("__elephc_refl_op_lazy_part", vec![e_call("__elephc_lazy_slot", vec![e_var("address")]), e_null(), e_int(12)])),
                        s_assign("address", e_call("__elephc_lazy_address", vec![e_var("object")])),
                    ]),
                ],
                vec![],
                None,
            ),
            s_return(e_var("shells")),
        ])
        .build()
}

/// Builds `__elephc_lazy_wrap`.
fn decl_fn_elephc_lazy_wrap() -> Stmt {
    function("__elephc_lazy_wrap")
        .param("shells", t_array())
        .param("clone", t_mixed())
        .returns(t_mixed())
        .body(vec![
            s_for(Some(s_assign("i", e_binop(e_call("count", vec![e_var("shells")]), BinOp::Sub, e_int(1)))), Some(e_binop(e_var("i"), BinOp::GtEq, e_int(0))), Some(s_expr(e_post_dec("i"))), vec![
                s_assign("shell", e_index(e_var("shells"), e_var("i"))),
                s_assign("address", e_call("__elephc_lazy_address", vec![e_var("shell")])),
                s_expr(e_call("__elephc_refl_op_lazy_part", vec![e_call("__elephc_lazy_slot", vec![e_var("address")]), e_var("clone"), e_int(13)])),
                s_expr(e_call("__elephc_lazy_mark", vec![e_var("address"), e_int(0), e_int(61440)])),
                s_assign("clone", e_var("shell")),
            ]),
            s_return(e_var("clone")),
        ])
        .build()
}

/// Builds `__elephc_lazy_cell`.
fn decl_fn_elephc_lazy_cell() -> Stmt {
    function("__elephc_lazy_cell")
        .param("address", TypeExpr::Int)
        .returns(TypeExpr::Int)
        .body(vec![
            s_if(
                e_not(e_call("__elephc_lazy_delegates", vec![e_var("address")])),
                vec![
                    s_return(e_int(0)),
                ],
                vec![],
                None,
            ),
            s_assign("cell", e_cast(CastType::Int, e_call("__elephc_refl_op_lazy_part", vec![e_call("__elephc_lazy_slot", vec![e_var("address")]), e_null(), e_int(15)]))),
            s_assign("inner", e_call("__elephc_lazy_cell", vec![e_call("__elephc_refl_op_lazy_word", vec![e_binop(e_var("cell"), BinOp::Add, e_int(8)), e_int(0), e_int(0)])])),
            s_return(e_ternary(e_binop(e_var("inner"), BinOp::StrictEq, e_int(0)), e_var("cell"), e_var("inner"))),
        ])
        .build()
}

/// Builds `__elephc_lazy_reaches`.
fn decl_fn_elephc_lazy_reaches() -> Stmt {
    function("__elephc_lazy_reaches")
        .param("object", t_mixed())
        .param("address", TypeExpr::Int)
        .param("name", TypeExpr::Str)
        .param("tag", TypeExpr::Str)
        .returns(TypeExpr::Bool)
        .body(vec![
            s_assign("own", e_call("get_class", vec![e_var("object")])),
            s_assign("class", e_call("__elephc_refl_class", vec![e_var("own")])),
            s_assign("scope", e_call("substr", vec![e_var("tag"), e_int(2)])),
            s_assign("record", e_null()),
            s_assign("p", e_null()),
            s_if(
                e_binop(e_binop(e_binop(e_var("scope"), BinOp::StrictNotEq, e_str("")), BinOp::And, e_binop(e_var("scope"), BinOp::StrictNotEq, e_var("own"))), BinOp::And, e_call("is_a", vec![e_var("object"), e_var("scope")])),
                vec![
                    s_assign("record", e_call("__elephc_refl_class", vec![e_var("scope")])),
                    s_foreach(e_null_coalesce(e_index(e_var("record"), e_str("p")), e_array(vec![])), None, "candidate", vec![
                        s_if(
                            e_binop(e_binop(e_index(e_var("candidate"), e_str("n")), BinOp::StrictEq, e_var("name")), BinOp::And, e_binop(e_binop(e_index(e_var("candidate"), e_str("flags")), BinOp::BitAnd, e_int(20)), BinOp::StrictEq, e_int(4))),
                            vec![
                                s_assign("p", e_var("candidate")),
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
                e_binop(e_var("p"), BinOp::StrictEq, e_null()),
                vec![
                    s_assign("entry", e_null_coalesce(e_index(e_call("__elephc_refl_properties", vec![e_var("class")]), e_var("name")), e_null())),
                    s_if(
                        e_binop(e_var("entry"), BinOp::StrictNotEq, e_null()),
                        vec![
                            s_assign("owner", e_index(e_var("entry"), e_int(0))),
                            s_assign("record", e_call("__elephc_refl_class", vec![e_var("owner")])),
                            s_assign("p", e_index(e_index(e_var("record"), e_str("p")), e_index(e_var("entry"), e_int(1)))),
                            s_if(
                                e_binop(e_index(e_var("p"), e_str("flags")), BinOp::BitAnd, e_int(4)),
                                vec![
                                    s_if(
                                        e_binop(e_var("scope"), BinOp::StrictNotEq, e_var("owner")),
                                        vec![
                                            s_if(
                                                e_binop(e_var("owner"), BinOp::StrictEq, e_var("own")),
                                                vec![
                                                    s_return(e_bool(false)),
                                                ],
                                                vec![],
                                                None,
                                            ),
                                            s_assign("p", e_null()),
                                        ],
                                        vec![],
                                        None,
                                    ),
                                ],
                                vec![
                                (e_binop(e_binop(e_index(e_var("p"), e_str("flags")), BinOp::BitAnd, e_int(2)), BinOp::And, e_binop(e_binop(e_var("scope"), BinOp::StrictEq, e_str("")), BinOp::Or, e_binop(e_not(e_call("is_a", vec![e_var("scope"), e_var("owner"), e_bool(true)])), BinOp::And, e_not(e_call("is_a", vec![e_var("owner"), e_var("scope"), e_bool(true)]))))), vec![
                                    s_return(e_bool(false)),
                                ]),
                            ],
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
            s_if(
                e_binop(e_var("p"), BinOp::StrictNotEq, e_null()),
                vec![
                    s_if(
                        e_binop(e_index(e_var("p"), e_str("flags")), BinOp::BitAnd, e_int(528)),
                        vec![
                            s_return(e_bool(false)),
                        ],
                        vec![],
                        None,
                    ),
                    s_if(
                        e_binop(e_binop(e_index(e_var("tag"), e_int(1)), BinOp::StrictNotEq, e_str("h")), BinOp::And, e_binop(e_call("isset", vec![e_index(e_var("p"), e_str("get"))]), BinOp::Or, e_call("isset", vec![e_index(e_var("p"), e_str("set"))]))),
                        vec![
                            s_return(e_bool(false)),
                        ],
                        vec![],
                        None,
                    ),
                    s_assign("id", e_call("__elephc_refl_op_lazy_word", vec![e_var("address"), e_int(0), e_int(0)])),
                    s_assign("i", e_call("__elephc_lazy_row_of", vec![e_var("id"), e_var("record"), e_var("p")])),
                    s_if(
                        e_binop(e_var("i"), BinOp::Lt, e_int(0)),
                        vec![
                            s_return(e_bool(false)),
                        ],
                        vec![],
                        None,
                    ),
                    s_assign("row", e_index(e_call("__elephc_lazy_rows", vec![e_var("id")]), e_var("i"))),
                    s_if(
                        e_not(e_call("__elephc_lazy_undef", vec![e_var("address"), e_index(e_var("row"), e_int(1)), e_index(e_var("row"), e_int(2))])),
                        vec![
                            s_return(e_bool(false)),
                        ],
                        vec![],
                        None,
                    ),
                    s_if(
                        e_call("__elephc_lazy_delegates", vec![e_var("address")]),
                        vec![
                            s_return(e_bool(true)),
                        ],
                        vec![],
                        None,
                    ),
                    s_assign("state", e_call("__elephc_refl_op_lazy_part", vec![e_call("__elephc_lazy_slot", vec![e_var("address")]), e_null(), e_int(4)])),
                    s_return(e_not(e_call("isset", vec![e_index(e_prop(e_var("state"), "skipped"), e_var("i"))]))),
                ],
                vec![],
                None,
            ),
            s_assign("methods", e_call("__elephc_refl_methods", vec![e_var("class")])),
            s_if(
                e_binop(e_index(e_var("tag"), e_int(0)), BinOp::StrictEq, e_str("p")),
                vec![
                    s_if(
                        e_call("isset", vec![e_index(e_var("methods"), e_str("__isset"))]),
                        vec![
                            s_if(
                                e_not(e_call("__elephc_lazy_guarded", vec![e_var("address"), e_var("name"), e_str("i")])),
                                vec![
                                    s_return(e_call("__elephc_lazy_runs", vec![e_var("address"), e_var("name"), e_str("i")])),
                                ],
                                vec![],
                                None,
                            ),
                            s_return(e_binop(e_not(e_call("isset", vec![e_index(e_var("methods"), e_str("__get"))])), BinOp::Or, e_call("__elephc_lazy_guarded", vec![e_var("address"), e_var("name"), e_str("r")]))),
                        ],
                        vec![],
                        None,
                    ),
                    s_array_assign("tag", e_int(0), e_str("r")),
                ],
                vec![],
                None,
            ),
            s_assign("magic", e_array_assoc(vec![(e_str("r"), e_str("__get")), (e_str("w"), e_str("__get")), (e_str("i"), e_str("__isset")), (e_str("s"), e_str("__set")), (e_str("u"), e_str("__unset"))])),
            s_return(e_binop(e_not(e_call("isset", vec![e_index(e_var("methods"), e_index(e_var("magic"), e_index(e_var("tag"), e_int(0))))])), BinOp::Or, e_call("__elephc_lazy_runs", vec![e_var("address"), e_var("name"), e_var("tag")]))),
        ])
        .build()
}

/// Builds `__elephc_lazy_runs`.
fn decl_fn_elephc_lazy_runs() -> Stmt {
    function("__elephc_lazy_runs")
        .param("address", TypeExpr::Int)
        .param("name", TypeExpr::Str)
        .param("tag", TypeExpr::Str)
        .returns(TypeExpr::Bool)
        .body(vec![
            s_return(e_binop(e_call("__elephc_lazy_guarded", vec![e_var("address"), e_var("name"), e_var("tag")]), BinOp::Or, e_binop(e_call("__elephc_lazy_delegates", vec![e_var("address")]), BinOp::And, e_call("__elephc_lazy_guarded", vec![e_call("__elephc_lazy_real", vec![e_var("address")]), e_var("name"), e_var("tag")])))),
        ])
        .build()
}

/// Builds `__elephc_lazy_real`.
fn decl_fn_elephc_lazy_real() -> Stmt {
    function("__elephc_lazy_real")
        .param("address", TypeExpr::Int)
        .returns(TypeExpr::Int)
        .body(vec![
            s_assign("cell", e_cast(CastType::Int, e_call("__elephc_refl_op_lazy_part", vec![e_call("__elephc_lazy_slot", vec![e_var("address")]), e_null(), e_int(15)]))),
            s_return(e_call("__elephc_refl_op_lazy_word", vec![e_binop(e_var("cell"), BinOp::Add, e_int(8)), e_int(0), e_int(0)])),
        ])
        .build()
}

/// Builds `__elephc_lazy_guarded`.
fn decl_fn_elephc_lazy_guarded() -> Stmt {
    function("__elephc_lazy_guarded")
        .param("address", TypeExpr::Int)
        .param("name", TypeExpr::Str)
        .param("tag", TypeExpr::Str)
        .returns(TypeExpr::Bool)
        .body(vec![
            s_if(
                e_binop(e_index(e_var("tag"), e_int(0)), BinOp::StrictEq, e_str("p")),
                vec![
                    s_return(e_binop(e_call("__elephc_lazy_guarded", vec![e_var("address"), e_var("name"), e_str("r")]), BinOp::Or, e_call("__elephc_lazy_guarded", vec![e_var("address"), e_var("name"), e_str("i")]))),
                ],
                vec![],
                None,
            ),
            s_assign("kind", e_index(e_array_assoc(vec![(e_str("r"), e_int(16)), (e_str("w"), e_int(16)), (e_str("i"), e_int(17)), (e_str("u"), e_int(18)), (e_str("s"), e_int(19))]), e_index(e_var("tag"), e_int(0)))),
            s_return(e_binop(e_call("__elephc_refl_op_lazy_part", vec![e_var("address"), e_var("name"), e_var("kind")]), BinOp::StrictNotEq, e_int(0))),
        ])
        .build()
}

/// Builds `__elephc_lazy_touch`.
fn decl_fn_elephc_lazy_touch() -> Stmt {
    function("__elephc_lazy_touch")
        .param("address", TypeExpr::Int)
        .param("name", TypeExpr::Str)
        .param("tag", TypeExpr::Str)
        .returns(TypeExpr::Int)
        .body(vec![
            s_if(
                e_binop(e_var("tag"), BinOp::StrictEq, e_str("b")),
                vec![
                    s_return(e_call("__elephc_lazy_cell", vec![e_var("address")])),
                ],
                vec![],
                None,
            ),
            s_assign("object", e_call("__elephc_refl_op_lazy_part", vec![e_var("address"), e_null(), e_int(1)])),
            s_assign("walk", e_binop(e_binop(e_var("tag"), BinOp::StrictEq, e_str("f")), BinOp::Or, e_binop(e_var("tag"), BinOp::StrictEq, e_str("z")))),
            s_if(
                e_binop(e_not(e_var("walk")), BinOp::And, e_not(e_call("__elephc_lazy_reaches", vec![e_var("object"), e_var("address"), e_var("name"), e_var("tag")]))),
                vec![
                    s_return(e_int(0)),
                ],
                vec![],
                None,
            ),
            s_if(
                e_binop(e_binop(e_var("tag"), BinOp::StrictEq, e_str("z")), BinOp::And, e_not(e_call("__elephc_lazy_delegates", vec![e_var("address")]))),
                vec![
                    s_assign("state", e_call("__elephc_refl_op_lazy_part", vec![e_call("__elephc_lazy_slot", vec![e_var("address")]), e_null(), e_int(4)])),
                    s_if(
                        e_binop(e_prop(e_var("state"), "options"), BinOp::BitAnd, e_int(8)),
                        vec![
                            s_return(e_int(0)),
                        ],
                        vec![],
                        None,
                    ),
                ],
                vec![],
                None,
            ),
            s_assign("guarded", e_binop(e_not(e_var("walk")), BinOp::And, e_call("__elephc_lazy_guarded", vec![e_var("address"), e_var("name"), e_var("tag")]))),
            s_expr(e_call("__elephc_lazy_init", vec![e_var("object")])),
            s_assign("cell", e_call("__elephc_lazy_cell", vec![e_var("address")])),
            s_if(
                e_binop(e_binop(e_var("cell"), BinOp::StrictNotEq, e_int(0)), BinOp::And, e_not(e_var("walk"))),
                vec![
                    s_assign("real", e_call("__elephc_refl_op_lazy_word", vec![e_binop(e_var("cell"), BinOp::Add, e_int(8)), e_int(0), e_int(0)])),
                    s_if(
                        e_binop(e_call("__elephc_lazy_bits", vec![e_var("real")]), BinOp::BitAnd, e_int(8192)),
                        vec![
                            s_assign("inner", e_call("__elephc_lazy_touch", vec![e_var("real"), e_var("name"), e_var("tag")])),
                            s_return(e_ternary(e_binop(e_var("inner"), BinOp::StrictEq, e_int(0)), e_var("cell"), e_var("inner"))),
                        ],
                        vec![],
                        None,
                    ),
                    s_if(
                        e_var("guarded"),
                        vec![
                            s_expr(e_call("__elephc_refl_op_lazy_word", vec![e_var("real"), e_int(0), e_int(4)])),
                        ],
                        vec![],
                        None,
                    ),
                ],
                vec![],
                None,
            ),
            s_return(e_var("cell")),
        ])
        .build()
}

/// Builds `__elephc_lazy_refuse_internal`.
fn decl_fn_elephc_lazy_refuse_internal() -> Stmt {
    function("__elephc_lazy_refuse_internal")
        .param("class", t_mixed())
        .returns(TypeExpr::Void)
        .body(vec![
            s_if(
                e_call("isset", vec![e_index(e_var("class"), e_str("int"))]),
                vec![
                    s_if(
                        e_binop(e_index(e_var("class"), e_str("n")), BinOp::StrictNotEq, e_str("stdClass")),
                        vec![
                            s_throw(e_new("Error", vec![e_binop(e_binop(e_str("Cannot make instance of internal class lazy: "), BinOp::Concat, e_index(e_var("class"), e_str("n"))), BinOp::Concat, e_str(" is internal"))])),
                        ],
                        vec![],
                        None,
                    ),
                    s_return_void(),
                ],
                vec![],
                None,
            ),
            s_assign("parent", e_ternary(e_call("isset", vec![e_index(e_var("class"), e_str("parent"))]), e_call("__elephc_refl_class", vec![e_index(e_var("class"), e_str("parent"))]), e_null())),
            s_while(e_binop(e_var("parent"), BinOp::StrictNotEq, e_null()), vec![
                s_if(
                    e_binop(e_call("isset", vec![e_index(e_var("parent"), e_str("int"))]), BinOp::And, e_binop(e_index(e_var("parent"), e_str("n")), BinOp::StrictNotEq, e_str("stdClass"))),
                    vec![
                        s_throw(e_new("Error", vec![e_binop(e_binop(e_binop(e_str("Cannot make instance of internal class lazy: "), BinOp::Concat, e_index(e_var("class"), e_str("n"))), BinOp::Concat, e_str(" inherits internal class ")), BinOp::Concat, e_index(e_var("parent"), e_str("n")))])),
                    ],
                    vec![],
                    None,
                ),
                s_assign("parent", e_ternary(e_call("isset", vec![e_index(e_var("parent"), e_str("parent"))]), e_call("__elephc_refl_class", vec![e_index(e_var("parent"), e_str("parent"))]), e_null())),
            ]),
        ])
        .build()
}

/// Builds `__elephc_lazy_attach`.
fn decl_fn_elephc_lazy_attach() -> Stmt {
    function("__elephc_lazy_attach")
        .param("object", t_mixed())
        .param("initializer", t_mixed())
        .param("options", TypeExpr::Int)
        .param("proxy", TypeExpr::Bool)
        .param("skipped", t_array())
        .returns(TypeExpr::Void)
        .body(vec![
            s_assign("address", e_call("__elephc_lazy_address", vec![e_var("object")])),
            s_if(
                e_binop(e_call("__elephc_lazy_left", vec![e_var("object"), e_var("address"), e_var("skipped")]), BinOp::StrictEq, e_int(0)),
                vec![
                    s_return_void(),
                ],
                vec![],
                None,
            ),
            s_assign("state", e_new("__ElephcLazyState", vec![])),
            s_prop_assign(e_var("state"), "initializer", e_var("initializer")),
            s_prop_assign(e_var("state"), "options", e_var("options")),
            s_prop_assign(e_var("state"), "proxy", e_var("proxy")),
            s_prop_assign(e_var("state"), "skipped", e_var("skipped")),
            s_expr(e_call("__elephc_refl_op_lazy_part", vec![e_call("__elephc_lazy_slot", vec![e_var("address")]), e_var("state"), e_int(5)])),
            s_expr(e_call("__elephc_lazy_mark", vec![e_var("address"), e_int(0), e_ternary(e_var("proxy"), e_int(57344), e_int(24576))])),
            s_if(
                e_binop(e_var("options"), BinOp::Lt, e_int(0)),
                vec![
                    s_expr(e_call("__elephc_lazy_touch", vec![e_var("address"), e_str(""), e_str("f")])),
                    s_expr(e_call("__elephc_lazy_wrap", vec![e_call("__elephc_lazy_shells", vec![e_var("object")]), e_call("__elephc_lazy_cloned", vec![e_var("object")])])),
                ],
                vec![],
                None,
            ),
        ])
        .build()
}

/// Builds `__elephc_lazy_options`.
fn decl_fn_elephc_lazy_options() -> Stmt {
    function("__elephc_lazy_options")
        .param("options", TypeExpr::Int)
        .param("method", TypeExpr::Str)
        .param("position", TypeExpr::Int)
        .returns(TypeExpr::Void)
        .body(vec![
            s_if(
                e_binop(e_var("options"), BinOp::BitAnd, e_binop(e_neg(e_int(1)), BinOp::BitXor, e_int(24))),
                vec![
                    s_throw(e_new("ReflectionException", vec![e_binop(e_binop(e_binop(e_binop(e_str("ReflectionClass::"), BinOp::Concat, e_var("method")), BinOp::Concat, e_str("(): Argument #")), BinOp::Concat, e_var("position")), BinOp::Concat, e_str(" ($options) contains invalid flags"))])),
                ],
                vec![],
                None,
            ),
            s_if(
                e_binop(e_binop(e_var("position"), BinOp::StrictEq, e_int(2)), BinOp::And, e_binop(e_var("options"), BinOp::BitAnd, e_int(16))),
                vec![
                    s_throw(e_new("ReflectionException", vec![e_binop(e_binop(e_str("ReflectionClass::"), BinOp::Concat, e_var("method")), BinOp::Concat, e_str("(): Argument #2 ($options) does not accept ReflectionClass::SKIP_DESTRUCTOR"))])),
                ],
                vec![],
                None,
            ),
        ])
        .build()
}

/// Builds `__elephc_lazy_create`.
fn decl_fn_elephc_lazy_create() -> Stmt {
    function("__elephc_lazy_create")
        .param("class", t_mixed())
        .param("initializer", t_mixed())
        .param("options", TypeExpr::Int)
        .param("proxy", TypeExpr::Bool)
        .returns(t_mixed())
        .body(vec![
            s_expr(e_call("__elephc_lazy_refuse_internal", vec![e_var("class")])),
            s_assign("object", e_call("__elephc_refl_instance", vec![e_index(e_var("class"), e_str("n"))])),
            s_expr(e_call("__elephc_lazy_strip", vec![e_var("object"), e_call("__elephc_lazy_address", vec![e_var("object")]), e_array(vec![])])),
            s_expr(e_call("__elephc_lazy_attach", vec![e_var("object"), e_var("initializer"), e_var("options"), e_var("proxy"), e_array(vec![])])),
            s_return(e_var("object")),
        ])
        .build()
}

/// Builds `__elephc_lazy_reset`.
fn decl_fn_elephc_lazy_reset() -> Stmt {
    function("__elephc_lazy_reset")
        .param("class", t_mixed())
        .param("object", t_mixed())
        .param("initializer", t_mixed())
        .param("options", TypeExpr::Int)
        .param("proxy", TypeExpr::Bool)
        .returns(TypeExpr::Void)
        .body(vec![
            s_assign("address", e_call("__elephc_lazy_address", vec![e_var("object")])),
            s_assign("bits", e_call("__elephc_lazy_bits", vec![e_var("address")])),
            s_if(
                e_binop(e_binop(e_var("bits"), BinOp::BitAnd, e_int(12288)), BinOp::StrictEq, e_int(8192)),
                vec![
                    s_throw(e_new("ReflectionException", vec![e_str("Object is already lazy")])),
                ],
                vec![],
                None,
            ),
            s_expr(e_call("__elephc_lazy_refuse_internal", vec![e_var("class")])),
            s_if(
                e_binop(e_var("bits"), BinOp::BitAnd, e_int(8192)),
                vec![
                    s_expr(e_call("__elephc_lazy_mark", vec![e_var("address"), e_int(61440), e_int(0)])),
                    s_expr(e_call("__elephc_refl_op_lazy_part", vec![e_call("__elephc_lazy_slot", vec![e_var("address")]), e_null(), e_int(14)])),
                ],
                vec![],
                Some(vec![
                s_if(
                    e_binop(e_var("bits"), BinOp::BitAnd, e_int(4096)),
                    vec![
                        s_throw(e_new("Error", vec![e_str("Can not reset an object while it is being initialized")])),
                    ],
                    vec![],
                    None,
                ),
                s_if(
                    e_binop(e_not(e_binop(e_var("options"), BinOp::BitAnd, e_int(16))), BinOp::And, e_not(e_binop(e_var("bits"), BinOp::BitAnd, e_int(16384)))),
                    vec![
                        s_assign("own", e_call("__elephc_refl_class", vec![e_call("get_class", vec![e_var("object")])])),
                        s_if(
                            e_call("isset", vec![e_index(e_call("__elephc_refl_methods", vec![e_var("own")]), e_str("__destruct"))]),
                            vec![
                                s_expr(e_call("__elephc_lazy_mark", vec![e_var("address"), e_int(0), e_int(16384)])),
                                s_expr(e_method_call(e_var("object"), "__destruct", vec![])),
                            ],
                            vec![],
                            None,
                        ),
                    ],
                    vec![],
                    None,
                ),
                s_expr(e_call("__elephc_lazy_mark", vec![e_var("address"), e_int(16384), e_int(0)])),
            ]),
            ),
            s_assign("own", e_call("__elephc_refl_class", vec![e_call("get_class", vec![e_var("object")])])),
            s_assign("count", e_call("count", vec![e_call("__elephc_lazy_rows", vec![e_cast(CastType::Int, e_call("__elephc_refl_op_lazy_part", vec![e_index(e_var("class"), e_str("n")), e_null(), e_int(3)]))])])),
            s_assign("kept", e_array(vec![])),
            s_foreach(e_call("__elephc_lazy_rows", vec![e_call("__elephc_refl_op_lazy_word", vec![e_var("address"), e_int(0), e_int(0)])]), Some("i"), "row", vec![
                s_if(
                    e_binop(e_var("i"), BinOp::GtEq, e_var("count")),
                    vec![
                        s_array_assign("kept", e_var("i"), e_bool(true)),
                    ],
                    vec![
                    (e_not(e_call("__elephc_lazy_undef", vec![e_var("address"), e_index(e_var("row"), e_int(1)), e_index(e_var("row"), e_int(2))])), vec![
                        s_assign("entry", e_call("__elephc_lazy_entry", vec![e_var("own"), e_index(e_var("row"), e_int(0))])),
                        s_assign("flags", e_index(e_index(e_index(e_index(e_var("entry"), e_int(0)), e_str("p")), e_index(e_var("entry"), e_int(1))), e_str("flags"))),
                        s_if(
                            e_binop(e_binop(e_var("flags"), BinOp::BitAnd, e_int(128)), BinOp::And, e_binop(e_binop(e_var("flags"), BinOp::BitAnd, e_int(32)), BinOp::Or, e_binop(e_null_coalesce(e_index(e_var("own"), e_str("flags")), e_int(0)), BinOp::BitAnd, e_int(32)))),
                            vec![
                                s_array_assign("kept", e_var("i"), e_bool(true)),
                            ],
                            vec![],
                            None,
                        ),
                    ]),
                ],
                    None,
                ),
            ]),
            s_expr(e_call("__elephc_lazy_strip", vec![e_var("object"), e_var("address"), e_var("kept")])),
            s_expr(e_call("__elephc_lazy_attach", vec![e_var("object"), e_var("initializer"), e_var("options"), e_var("proxy"), e_var("kept")])),
        ])
        .build()
}

/// Builds `__elephc_lazy_behind`.
fn decl_fn_elephc_lazy_behind() -> Stmt {
    function("__elephc_lazy_behind")
        .param("object", t_mixed())
        .returns(t_mixed())
        .body(vec![
            s_assign("address", e_call("__elephc_lazy_address", vec![e_var("object")])),
            s_while(e_call("__elephc_lazy_delegates", vec![e_var("address")]), vec![
                s_assign("object", e_call("__elephc_refl_op_lazy_part", vec![e_call("__elephc_lazy_slot", vec![e_var("address")]), e_null(), e_int(12)])),
                s_assign("address", e_call("__elephc_lazy_address", vec![e_var("object")])),
            ]),
            s_return(e_var("object")),
        ])
        .build()
}

/// Builds `ReflectionClass`.
fn decl_class_reflectionclass() -> Stmt {
    class("ReflectionClass")
        .method(
            method("__elephc_lazy_argument")
                .private()
                .param("object", t_mixed())
                .param("method", TypeExpr::Str)
                .returns(TypeExpr::Void)
                .body(vec![
                    s_if(
                        e_not(e_call("__elephc_refl_is_instance", vec![e_var("object"), e_this_prop("__c")])),
                        vec![
                            s_throw(e_new("TypeError", vec![e_binop(e_binop(e_binop(e_binop(e_binop(e_binop(e_str("ReflectionClass::"), BinOp::Concat, e_var("method")), BinOp::Concat, e_str("(): Argument #1 ($object) must be of type ")), BinOp::Concat, e_index(e_this_prop("__c"), e_str("n"))), BinOp::Concat, e_str(", ")), BinOp::Concat, e_call("__elephc_refl_given", vec![e_var("object")])), BinOp::Concat, e_str(" given"))])),
                        ],
                        vec![],
                        None,
                    ),
                ]),
        )
        .method(
            method("newLazyGhost")
                .param("initializer", t_class("callable"))
                .param_default("options", TypeExpr::Int, e_int(0))
                .returns(t_mixed())
                .body(vec![
                    s_expr(e_call("__elephc_lazy_options", vec![e_var("options"), e_str("newLazyGhost"), e_int(2)])),
                    s_return(e_call("__elephc_lazy_create", vec![e_this_prop("__c"), e_var("initializer"), e_var("options"), e_bool(false)])),
                ]),
        )
        .method(
            method("newLazyProxy")
                .param("factory", t_class("callable"))
                .param_default("options", TypeExpr::Int, e_int(0))
                .returns(t_mixed())
                .body(vec![
                    s_expr(e_call("__elephc_lazy_options", vec![e_var("options"), e_str("newLazyProxy"), e_int(2)])),
                    s_return(e_call("__elephc_lazy_create", vec![e_this_prop("__c"), e_var("factory"), e_var("options"), e_bool(true)])),
                ]),
        )
        .method(
            method("resetAsLazyGhost")
                .param("object", t_class("object"))
                .param("initializer", t_class("callable"))
                .param_default("options", TypeExpr::Int, e_int(0))
                .returns(TypeExpr::Void)
                .body(vec![
                    s_expr(e_method_call(e_this(), "__elephc_lazy_argument", vec![e_var("object"), e_str("resetAsLazyGhost")])),
                    s_expr(e_call("__elephc_lazy_options", vec![e_var("options"), e_str("resetAsLazyGhost"), e_int(3)])),
                    s_expr(e_call("__elephc_lazy_reset", vec![e_this_prop("__c"), e_var("object"), e_var("initializer"), e_var("options"), e_bool(false)])),
                ]),
        )
        .method(
            method("resetAsLazyProxy")
                .param("object", t_class("object"))
                .param("factory", t_class("callable"))
                .param_default("options", TypeExpr::Int, e_int(0))
                .returns(TypeExpr::Void)
                .body(vec![
                    s_expr(e_method_call(e_this(), "__elephc_lazy_argument", vec![e_var("object"), e_str("resetAsLazyProxy")])),
                    s_expr(e_call("__elephc_lazy_options", vec![e_var("options"), e_str("resetAsLazyProxy"), e_int(3)])),
                    s_expr(e_call("__elephc_lazy_reset", vec![e_this_prop("__c"), e_var("object"), e_var("factory"), e_var("options"), e_bool(true)])),
                ]),
        )
        .method(
            method("initializeLazyObject")
                .param("object", t_class("object"))
                .returns(t_mixed())
                .body(vec![
                    s_expr(e_method_call(e_this(), "__elephc_lazy_argument", vec![e_var("object"), e_str("initializeLazyObject")])),
                    s_return(e_call("__elephc_lazy_init", vec![e_var("object")])),
                ]),
        )
        .method(
            method("isUninitializedLazyObject")
                .param("object", t_class("object"))
                .returns(TypeExpr::Bool)
                .body(vec![
                    s_expr(e_method_call(e_this(), "__elephc_lazy_argument", vec![e_var("object"), e_str("isUninitializedLazyObject")])),
                    s_assign("address", e_call("__elephc_lazy_address", vec![e_var("object")])),
                    s_return(e_binop(e_binop(e_call("__elephc_lazy_bits", vec![e_var("address")]), BinOp::BitAnd, e_int(12288)), BinOp::StrictEq, e_int(8192))),
                ]),
        )
        .method(
            method("markLazyObjectAsInitialized")
                .param("object", t_class("object"))
                .returns(t_mixed())
                .body(vec![
                    s_expr(e_method_call(e_this(), "__elephc_lazy_argument", vec![e_var("object"), e_str("markLazyObjectAsInitialized")])),
                    s_assign("address", e_call("__elephc_lazy_address", vec![e_var("object")])),
                    s_if(
                        e_not(e_binop(e_call("__elephc_lazy_bits", vec![e_var("address")]), BinOp::BitAnd, e_int(8192))),
                        vec![
                            s_return(e_var("object")),
                        ],
                        vec![],
                        None,
                    ),
                    s_assign("slot", e_call("__elephc_lazy_slot", vec![e_var("address")])),
                    s_if(
                        e_call("__elephc_lazy_delegates", vec![e_var("address")]),
                        vec![
                            s_return(e_call("__elephc_refl_op_lazy_part", vec![e_var("slot"), e_null(), e_int(12)])),
                        ],
                        vec![],
                        None,
                    ),
                    s_assign("state", e_call("__elephc_refl_op_lazy_part", vec![e_var("slot"), e_null(), e_int(4)])),
                    s_expr(e_call("__elephc_lazy_fill", vec![e_var("object"), e_var("address"), e_prop(e_var("state"), "skipped")])),
                    s_expr(e_call("__elephc_lazy_mark", vec![e_var("address"), e_int(57344), e_int(0)])),
                    s_expr(e_call("__elephc_refl_op_lazy_part", vec![e_var("slot"), e_null(), e_int(6)])),
                    s_return(e_var("object")),
                ]),
        )
        .method(
            method("getLazyInitializer")
                .param("object", t_class("object"))
                .returns(t_nullable(t_class("callable")))
                .body(vec![
                    s_expr(e_method_call(e_this(), "__elephc_lazy_argument", vec![e_var("object"), e_str("getLazyInitializer")])),
                    s_assign("address", e_call("__elephc_lazy_address", vec![e_var("object")])),
                    s_if(
                        e_binop(e_binop(e_call("__elephc_lazy_bits", vec![e_var("address")]), BinOp::BitAnd, e_int(12288)), BinOp::StrictNotEq, e_int(8192)),
                        vec![
                            s_return(e_null()),
                        ],
                        vec![],
                        None,
                    ),
                    s_assign("state", e_call("__elephc_refl_op_lazy_part", vec![e_call("__elephc_lazy_slot", vec![e_var("address")]), e_null(), e_int(4)])),
                    s_return(e_prop(e_var("state"), "initializer")),
                ]),
        )
        .build()
}

/// Builds `ReflectionProperty`.
fn decl_class_reflectionproperty() -> Stmt {
    class("ReflectionProperty")
        .method(
            method("__elephc_lazy_row")
                .protected()
                .param("object", t_class("object"))
                .param("that", t_mixed())
                .returns(t_array())
                .body(vec![
                    s_assign("address", e_call("__elephc_lazy_address", vec![e_var("object")])),
                    s_assign("id", e_call("__elephc_refl_op_lazy_word", vec![e_var("address"), e_int(0), e_int(0)])),
                    s_assign("i", e_call("__elephc_lazy_row_of", vec![e_var("id"), e_prop(e_var("that"), "__c"), e_prop(e_var("that"), "__p")])),
                    s_if(
                        e_binop(e_binop(e_var("i"), BinOp::Lt, e_int(0)), BinOp::Or, e_not(e_binop(e_call("__elephc_lazy_bits", vec![e_var("address")]), BinOp::BitAnd, e_int(8192)))),
                        vec![
                            s_return(e_array(vec![e_var("address"), e_var("i"), e_bool(false)])),
                        ],
                        vec![],
                        None,
                    ),
                    s_assign("row", e_index(e_call("__elephc_lazy_rows", vec![e_var("id")]), e_var("i"))),
                    s_assign("state", e_call("__elephc_refl_op_lazy_part", vec![e_call("__elephc_lazy_slot", vec![e_var("address")]), e_null(), e_int(4)])),
                    s_return(e_array(vec![e_var("address"), e_var("i"), e_binop(e_not(e_call("isset", vec![e_index(e_prop(e_var("state"), "skipped"), e_var("i"))])), BinOp::And, e_call("__elephc_lazy_undef", vec![e_var("address"), e_index(e_var("row"), e_int(1)), e_index(e_var("row"), e_int(2))]))])),
                ]),
        )
        .method(
            method("__elephc_lazy_settle")
                .protected()
                .param("object", t_class("object"))
                .param("address", TypeExpr::Int)
                .param("row", TypeExpr::Int)
                .param("settled", TypeExpr::Bool)
                .returns(TypeExpr::Void)
                .body(vec![
                    s_assign("slot", e_call("__elephc_lazy_slot", vec![e_var("address")])),
                    s_assign("state", e_call("__elephc_refl_op_lazy_part", vec![e_var("slot"), e_null(), e_int(4)])),
                    s_assign("skipped", e_prop(e_var("state"), "skipped")),
                    s_if(
                        e_var("settled"),
                        vec![
                            s_array_assign("skipped", e_var("row"), e_bool(true)),
                        ],
                        vec![],
                        Some(vec![
                        s_expr(e_call("unset", vec![e_index(e_var("skipped"), e_var("row"))])),
                    ]),
                    ),
                    s_prop_assign(e_var("state"), "skipped", e_var("skipped")),
                    s_if(
                        e_binop(e_var("settled"), BinOp::And, e_binop(e_call("__elephc_lazy_left", vec![e_var("object"), e_var("address"), e_var("skipped")]), BinOp::StrictEq, e_int(0))),
                        vec![
                            s_expr(e_call("__elephc_lazy_mark", vec![e_var("address"), e_int(57344), e_int(0)])),
                            s_expr(e_call("__elephc_refl_op_lazy_part", vec![e_var("slot"), e_null(), e_int(6)])),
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
                    s_assign("object", e_call("__elephc_lazy_behind", vec![e_var("object")])),
                    s_expr(e_method_call(e_this(), "__elephc_lazy", vec![e_var("object"), e_str("setRawValueWithoutLazyInitialization")])),
                    s_assign("that", e_method_call(e_this(), "__elephc_effective", vec![e_var("object")])),
                    s_assign("row", e_method_call(e_this(), "__elephc_lazy_row", vec![e_var("object"), e_var("that")])),
                    s_if(
                        e_not(e_index(e_var("row"), e_int(2))),
                        vec![
                            s_expr(e_method_call(e_var("that"), "__elephc_store", vec![e_var("object"), e_var("value")])),
                            s_return_void(),
                        ],
                        vec![],
                        None,
                    ),
                    s_expr(e_call("__elephc_lazy_mark", vec![e_index(e_var("row"), e_int(0)), e_int(8192), e_int(0)])),
                    s_try(vec![
                        s_expr(e_method_call(e_var("that"), "__elephc_store", vec![e_var("object"), e_var("value")])),
                    ], vec![
                    ], Some(vec![
                        s_expr(e_call("__elephc_lazy_mark", vec![e_index(e_var("row"), e_int(0)), e_int(0), e_int(8192)])),
                    ])),
                    s_expr(e_method_call(e_this(), "__elephc_lazy_settle", vec![e_var("object"), e_index(e_var("row"), e_int(0)), e_index(e_var("row"), e_int(1)), e_bool(true)])),
                ]),
        )
        .method(
            method("skipLazyInitialization")
                .param("object", t_class("object"))
                .returns(TypeExpr::Void)
                .body(vec![
                    s_assign("object", e_call("__elephc_lazy_behind", vec![e_var("object")])),
                    s_expr(e_method_call(e_this(), "__elephc_lazy", vec![e_var("object"), e_str("skipLazyInitialization")])),
                    s_assign("row", e_method_call(e_this(), "__elephc_lazy_row", vec![e_var("object"), e_method_call(e_this(), "__elephc_effective", vec![e_var("object")])])),
                    s_if(
                        e_not(e_index(e_var("row"), e_int(2))),
                        vec![
                            s_return_void(),
                        ],
                        vec![],
                        None,
                    ),
                    s_assign("kept", e_array(vec![])),
                    s_foreach(e_call("__elephc_lazy_rows", vec![e_call("__elephc_refl_op_lazy_word", vec![e_index(e_var("row"), e_int(0)), e_int(0), e_int(0)])]), Some("i"), "_", vec![
                        s_if(
                            e_binop(e_var("i"), BinOp::StrictNotEq, e_index(e_var("row"), e_int(1))),
                            vec![
                                s_array_assign("kept", e_var("i"), e_bool(true)),
                            ],
                            vec![],
                            None,
                        ),
                    ]),
                    s_expr(e_call("__elephc_lazy_fill", vec![e_var("object"), e_index(e_var("row"), e_int(0)), e_var("kept")])),
                    s_expr(e_method_call(e_this(), "__elephc_lazy_settle", vec![e_var("object"), e_index(e_var("row"), e_int(0)), e_index(e_var("row"), e_int(1)), e_bool(true)])),
                ]),
        )
        .method(
            method("isLazy")
                .param("object", t_class("object"))
                .returns(TypeExpr::Bool)
                .body(vec![
                    s_if(
                        e_not(e_call("__elephc_refl_is_instance", vec![e_var("object"), e_this_prop("__c")])),
                        vec![
                            s_throw(e_new("TypeError", vec![e_binop(e_binop(e_binop(e_binop(e_str("ReflectionProperty::isLazy(): Argument #1 ($object) must be of type "), BinOp::Concat, e_index(e_this_prop("__c"), e_str("n"))), BinOp::Concat, e_str(", ")), BinOp::Concat, e_call("get_class", vec![e_var("object")])), BinOp::Concat, e_str(" given"))])),
                        ],
                        vec![],
                        None,
                    ),
                    s_assign("object", e_call("__elephc_lazy_behind", vec![e_var("object")])),
                    s_assign("that", e_method_call(e_this(), "__elephc_effective", vec![e_var("object")])),
                    s_if(
                        e_binop(e_binop(e_prop(e_var("that"), "__p"), BinOp::StrictEq, e_null()), BinOp::Or, e_binop(e_method_call(e_var("that"), "__elephc_flags", vec![]), BinOp::BitAnd, e_int(528))),
                        vec![
                            s_return(e_bool(false)),
                        ],
                        vec![],
                        None,
                    ),
                    s_return(e_index(e_method_call(e_this(), "__elephc_lazy_row", vec![e_var("object"), e_var("that")]), e_int(2))),
                ]),
        )
        .build()
}

/// Builds the whole surface, one declaration per helper above.
pub(crate) fn lazy_declarations() -> Program {
    super::super::ordinary_declarations(|| {
        vec![
            decl_class_elephclazystate(),
            decl_fn_elephc_refl_op_lazy_word(),
            decl_fn_elephc_refl_op_lazy_part(),
            decl_fn_elephc_refl_op_blank(),
            decl_fn_elephc_lazy_address(),
            decl_fn_elephc_lazy_bits(),
            decl_fn_elephc_lazy_delegates(),
            decl_fn_elephc_lazy_mark(),
            decl_fn_elephc_lazy_slot(),
            decl_fn_elephc_lazy_rows(),
            decl_fn_elephc_lazy_undef(),
            decl_fn_elephc_lazy_swap(),
            decl_fn_elephc_lazy_fill(),
            decl_fn_elephc_lazy_strip(),
            decl_fn_elephc_lazy_entry(),
            decl_fn_elephc_lazy_row_of(),
            decl_fn_elephc_lazy_virtual(),
            decl_fn_elephc_lazy_left(),
            decl_fn_elephc_lazy_init_ghost(),
            decl_fn_elephc_lazy_compatible(),
            decl_fn_elephc_lazy_init_proxy(),
            decl_fn_elephc_lazy_init(),
            decl_fn_elephc_lazy_cloned(),
            decl_fn_elephc_lazy_shells(),
            decl_fn_elephc_lazy_wrap(),
            decl_fn_elephc_lazy_cell(),
            decl_fn_elephc_lazy_reaches(),
            decl_fn_elephc_lazy_runs(),
            decl_fn_elephc_lazy_real(),
            decl_fn_elephc_lazy_guarded(),
            decl_fn_elephc_lazy_touch(),
            decl_fn_elephc_lazy_refuse_internal(),
            decl_fn_elephc_lazy_attach(),
            decl_fn_elephc_lazy_options(),
            decl_fn_elephc_lazy_create(),
            decl_fn_elephc_lazy_reset(),
            decl_fn_elephc_lazy_behind(),
            decl_class_reflectionclass(),
            decl_class_reflectionproperty(),
        ]
    })
}
