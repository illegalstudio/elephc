//! Purpose:
//! Declares `request_parse_body()`, which reads the options and hands the body to `elephc-web`.
//!
//! Called from:
//! - `super::response_declarations()`, for the PHP 8.4 profile and later.
//!
//! Key details:
//! - The options are checked in `cache_request_parse_body_options()`'s order, before the request
//!   is looked at, with the same messages.
//! - Without a web server no request exists, so a valid call always throws, as in PHP's CLI.
//! - The bridge owns the limits, the messages and the files; see `crates/elephc-web/src/parse_body.rs`.

use crate::parser::ast::{BinOp, CType, CastType, Expr, Program, Stmt, TypeExpr};
use crate::synthetic_class::{
    e_neg,
    e_array, e_binop, e_bool, e_call, e_cast, e_concat, e_concat_all, e_int, e_new_fq, e_not,
    e_null, e_str, e_ternary, e_var, extern_fn, function, s_assign, s_else_if, s_expr, s_foreach,
    s_if, s_return, s_throw, t_array, t_mixed, t_nullable,
};

/// The options, in the order the bridge numbers them.
const OPTIONS: [&str; 5] = [
    "max_file_uploads",
    "max_input_vars",
    "max_multipart_body_parts",
    "post_max_size",
    "upload_max_filesize",
];

/// Declares the bridge functions the web form of `request_parse_body()` calls.
fn bridge_declarations() -> Program {
    vec![
        extern_fn("elephc_web_parse_body_option", "elephc_web")
            .param("index", CType::Int)
            .param("value", CType::Int)
            .returns(CType::Void)
            .build(),
        extern_fn("elephc_web_parse_body", "elephc_web").returns(CType::Int).build(),
        extern_fn("elephc_web_parse_body_ptr", "elephc_web")
            .param("part", CType::Int)
            .returns(CType::Ptr)
            .build(),
        extern_fn("elephc_web_parse_body_len", "elephc_web")
            .param("part", CType::Int)
            .returns(CType::Int)
            .build(),
    ]
}

/// Builds the throw of a `ValueError` about the options.
fn refuse(parts: Vec<Expr>) -> Stmt {
    let mut message = vec![e_str("Invalid ")];
    message.extend(parts);
    message.push(e_str(" in $options argument"));
    s_throw(e_new_fq("ValueError", vec![e_concat_all(message)]))
}

/// Spells the type of `$value` as `zend_zval_value_name()` does: `get_debug_type()`, except for
/// the two booleans and resources.
fn value_name() -> Expr {
    let value = || e_var("value");
    e_ternary(
        e_binop(value(), BinOp::StrictEq, e_bool(true)),
        e_str("true"),
        e_ternary(
            e_binop(value(), BinOp::StrictEq, e_bool(false)),
            e_str("false"),
            e_ternary(
                e_call("is_resource", vec![value()]),
                e_str("resource"),
                e_call("get_debug_type", vec![value()]),
            ),
        ),
    )
}

/// Checks every option and, in a `web` build, hands it to the bridge.
fn read_options(web: bool) -> Stmt {
    let index = OPTIONS.iter().enumerate().rev().fold(e_neg(e_int(1)), |rest, (index, name)| {
        e_ternary(
            e_binop(e_var("lower"), BinOp::StrictEq, e_str(name)),
            e_int(index as i64),
            rest,
        )
    });
    let mut body = vec![
        s_if(e_call("is_int", vec![e_var("key")]), vec![refuse(vec![e_str("integer key")])], vec![], None),
        s_assign("name", e_cast(CastType::String, e_var("key"))),
        s_if(
            e_binop(e_var("name"), BinOp::StrictEq, e_str("")),
            vec![refuse(vec![e_str("empty string key")])],
            vec![],
            None,
        ),
        s_assign("lower", e_call("strtolower", vec![e_var("name")])),
        s_assign("index", index),
        s_if(
            e_binop(e_var("index"), BinOp::Lt, e_int(0)),
            vec![refuse(vec![e_str("key \""), e_var("name"), e_str("\"")])],
            vec![],
            None,
        ),
        s_assign("_quantity", e_int(0)),
        s_else_if(
            vec![
                (
                    e_call("is_string", vec![e_var("value")]),
                    vec![s_assign(
                        "_quantity",
                        e_call("ini_parse_quantity", vec![e_cast(CastType::String, e_var("value"))]),
                    )],
                ),
                (
                    e_call("is_int", vec![e_var("value")]),
                    vec![s_assign("_quantity", e_cast(CastType::Int, e_var("value")))],
                ),
            ],
            Some(vec![refuse(vec![value_name(), e_str(" value")])]),
        ),
    ];
    if web {
        body.push(s_expr(e_call(
            "elephc_web_parse_body_option",
            vec![e_var("index"), e_var("_quantity")],
        )));
    }
    s_if(
        e_call("is_array", vec![e_var("options")]),
        vec![s_foreach(e_var("options"), Some("key"), "value", body)],
        vec![],
        None,
    )
}

/// Reads one part of the bridge's answer: its message or its result.
fn answer_part(part: i64) -> Expr {
    e_call(
        "__elephc_ptr_read_string",
        vec![
            e_call("elephc_web_parse_body_ptr", vec![e_int(part)]),
            e_call("elephc_web_parse_body_len", vec![e_int(part)]),
        ],
    )
}

/// Builds the throw of a `RequestParseBodyException`.
fn throw_exception(message: Expr) -> Stmt {
    s_throw(e_new_fq("RequestParseBodyException", vec![message]))
}

/// Declares `request_parse_body()` with what it calls.
pub(super) fn declarations(web: bool) -> Program {
    let mut declarations = if web { bridge_declarations() } else { Vec::new() };
    let mut body = Vec::new();
    if web {
        body.push(s_expr(e_call("elephc_web_parse_body_option", vec![e_neg(e_int(1)), e_int(0)])));
    }
    body.push(read_options(web));
    if web {
        body.extend([
            s_assign("thrown", e_call("elephc_web_parse_body", vec![])),
            s_assign("message", answer_part(0)),
            s_if(
                e_binop(e_var("thrown"), BinOp::StrictEq, e_int(1)),
                vec![throw_exception(e_var("message"))],
                vec![],
                None,
            ),
            s_assign("answer", answer_part(1)),
            s_if(
                e_not(e_binop(e_var("message"), BinOp::StrictEq, e_str(""))),
                vec![s_expr(e_call(
                    "__elephc_builtin_warning",
                    vec![e_concat(e_str("request_parse_body(): "), e_var("message"))],
                ))],
                vec![],
                None,
            ),
            s_assign("parsed", e_call("unserialize", vec![e_var("answer")])),
            s_return(e_ternary(
                e_call("is_array", vec![e_var("parsed")]),
                e_var("parsed"),
                e_array(vec![e_array(vec![]), e_array(vec![])]),
            )),
        ]);
    } else {
        body.push(throw_exception(e_str("Request does not provide a content type")));
    }
    // Refused before anything consumes the body.
    body.insert(0, super::refuse_extra_arguments("request_parse_body", "at most", 1));
    declarations.push(
        function("request_parse_body")
            .param_default("options", t_nullable(t_array()), e_null())
            .returns(TypeExpr::Array(Box::new(t_mixed())))
            .body(body)
            .build(),
    );
    declarations
}
