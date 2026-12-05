//! Purpose:
//! Injects the PHP 8.6 `error_include_args` argument formatter used by runtime
//! docref warnings.
//!
//! Called from:
//! - `crate::pipeline::compile()` before the OPcache/INI prelude so the formatter's
//!   `ini_get()` reference forces the shared INI surface into the binary.
//!
//! Key details:
//! - `__elephc_error_args_begin()` stores the formatted argument list in the hidden
//!   `$__elephc_error_args` global; the native `file_get_contents()` warning reads it.
//! - Formatting follows php-src's `smart_str_append_scalar`: single-quoted strings with
//!   `\\`/control escapes, `NULL`, `true`/`false`, decimal scalars, `Array`,
//!   `Object(Class)`, `Class::Case` for enums, and `Resource id #N`.
//! - The directive is PHP 8.6-only, so the prelude is injected only on that profile.

use crate::parser::ast::{BinOp, CastType, InstanceOfTarget, Program, TypeExpr};
use crate::synthetic_class::{
    e_array, e_binop, e_bool, e_call, e_cast, e_const, e_index, e_int, e_not, e_null, e_prop,
    e_spread, e_str, e_ternary, e_var, function, s_array_push, s_assign, s_continue, s_for,
    s_foreach, s_global_var, s_if, s_return, s_return_void, t_mixed,
};

/// Builds `$value instanceof \UnitEnum` for the enum-name branch.
fn e_is_unit_enum(value: crate::parser::ast::Expr) -> crate::parser::ast::Expr {
    crate::parser::ast::Expr::new(
        crate::parser::ast::ExprKind::InstanceOf {
            value: Box::new(value),
            target: InstanceOfTarget::Name(crate::names::Name::unqualified("\\UnitEnum")),
        },
        crate::span::Span::dummy(),
    )
}

/// Builds the PHP 8.6 `error_include_args` formatter declarations.
pub(crate) fn error_args_declarations() -> Program {
    let string_escape = {
        let mut body = vec![
            s_if(
                e_binop(
                    e_binop(e_var("ord"), BinOp::GtEq, e_int(32)),
                    BinOp::And,
                    e_binop(e_var("ord"), BinOp::LtEq, e_int(126)),
                ),
                vec![s_if(
                    e_not(e_binop(e_var("byte"), BinOp::StrictEq, e_str("\\"))),
                    vec![
                        s_assign(
                            "escaped",
                            e_binop(e_var("escaped"), BinOp::Concat, e_var("byte")),
                        ),
                        s_continue(1),
                    ],
                    vec![],
                    None,
                )],
                vec![],
                None,
            ),
            s_assign(
                "escaped",
                e_binop(e_var("escaped"), BinOp::Concat, e_str("\\")),
            ),
        ];
        for (byte, escape) in [
            ("\n", "n"),
            ("\r", "r"),
            ("\t", "t"),
            ("\x0c", "f"),
            ("\x0b", "v"),
            ("\\", "\\"),
        ] {
            body.push(s_if(
                e_binop(e_var("byte"), BinOp::StrictEq, e_str(byte)),
                vec![
                    s_assign(
                        "escaped",
                        e_binop(e_var("escaped"), BinOp::Concat, e_str(escape)),
                    ),
                    s_continue(1),
                ],
                vec![],
                None,
            ));
        }
        body.push(s_if(
            e_binop(e_var("ord"), BinOp::StrictEq, e_int(27)),
            vec![
                s_assign(
                    "escaped",
                    e_binop(e_var("escaped"), BinOp::Concat, e_str("e")),
                ),
                s_continue(1),
            ],
            vec![],
            None,
        ));
        body.push(s_assign(
            "escaped",
            e_binop(
                e_binop(e_var("escaped"), BinOp::Concat, e_str("x")),
                BinOp::Concat,
                e_call(
                    "strtoupper",
                    vec![e_call(
                        "str_pad",
                        vec![
                            e_call("dechex", vec![e_var("ord")]),
                            e_int(2),
                            e_str("0"),
                            e_const("STR_PAD_LEFT"),
                        ],
                    )],
                ),
            ),
        ));
        body
    };

    vec![
        function("__elephc_error_arg")
            .param("value", t_mixed())
            .returns(TypeExpr::Str)
            .body(vec![
                s_if(
                    e_binop(e_var("value"), BinOp::StrictEq, e_null()),
                    vec![s_return(e_str("NULL"))],
                    vec![],
                    None,
                ),
                s_if(
                    e_binop(e_var("value"), BinOp::StrictEq, e_bool(true)),
                    vec![s_return(e_str("true"))],
                    vec![],
                    None,
                ),
                s_if(
                    e_binop(e_var("value"), BinOp::StrictEq, e_bool(false)),
                    vec![s_return(e_str("false"))],
                    vec![],
                    None,
                ),
                s_if(
                    e_call("is_int", vec![e_var("value")]),
                    vec![s_return(e_cast(CastType::String, e_var("value")))],
                    vec![],
                    None,
                ),
                s_if(
                    e_call("is_float", vec![e_var("value")]),
                    vec![
                        s_assign("text", e_cast(CastType::String, e_var("value"))),
                        s_if(
                            e_binop(
                                e_call("is_finite", vec![e_var("value")]),
                                BinOp::And,
                                e_binop(
                                    e_binop(
                                        e_call("str_contains", vec![e_var("text"), e_str(".")]),
                                        BinOp::Or,
                                        e_call("str_contains", vec![e_var("text"), e_str("E")]),
                                    ),
                                    BinOp::Or,
                                    e_call("str_contains", vec![e_var("text"), e_str("e")]),
                                ),
                            ),
                            vec![],
                            vec![],
                            Some(vec![s_assign(
                                "text",
                                e_binop(e_var("text"), BinOp::Concat, e_str(".0")),
                            )]),
                        ),
                        s_return(e_var("text")),
                    ],
                    vec![],
                    None,
                ),
                s_if(
                    e_call("is_string", vec![e_var("value")]),
                    vec![
                        s_assign(
                            "maxLen",
                            e_call(
                                "ini_get",
                                vec![e_str("zend.exception_string_param_max_len")],
                            ),
                        ),
                        s_if(
                            e_binop(e_var("maxLen"), BinOp::StrictEq, e_bool(false)),
                            vec![s_assign("maxLen", e_int(15))],
                            vec![],
                            None,
                        ),
                        s_if(
                            e_binop(e_var("maxLen"), BinOp::StrictEq, e_str("")),
                            vec![s_assign("maxLen", e_int(15))],
                            vec![],
                            None,
                        ),
                        s_assign("maxLen", e_cast(CastType::Int, e_var("maxLen"))),
                        s_if(
                            e_binop(e_var("maxLen"), BinOp::Lt, e_int(0)),
                            vec![s_assign("maxLen", e_int(15))],
                            vec![],
                            None,
                        ),
                        s_if(
                            e_binop(e_var("maxLen"), BinOp::Gt, e_int(1_000_000)),
                            vec![s_assign("maxLen", e_int(15))],
                            vec![],
                            None,
                        ),
                        s_assign("length", e_call("strlen", vec![e_var("value")])),
                        s_assign(
                            "slice",
                            e_ternary(
                                e_binop(e_var("length"), BinOp::Gt, e_var("maxLen")),
                                e_call("substr", vec![e_var("value"), e_int(0), e_var("maxLen")]),
                                e_var("value"),
                            ),
                        ),
                        s_assign("escaped", e_str("")),
                        s_for(
                            Some(s_assign("i", e_int(0))),
                            Some(e_binop(
                                e_var("i"),
                                BinOp::Lt,
                                e_call("strlen", vec![e_var("slice")]),
                            )),
                            Some(s_assign(
                                "i",
                                e_binop(e_var("i"), BinOp::Add, e_int(1)),
                            )),
                            {
                                let mut body = vec![
                                    s_assign("byte", e_index(e_var("slice"), e_var("i"))),
                                    s_assign("ord", e_call("ord", vec![e_var("byte")])),
                                ];
                                body.extend(string_escape);
                                body
                            },
                        ),
                        s_if(
                            e_binop(e_var("length"), BinOp::Gt, e_var("maxLen")),
                            vec![s_assign(
                                "escaped",
                                e_binop(e_var("escaped"), BinOp::Concat, e_str("...")),
                            )],
                            vec![],
                            None,
                        ),
                        s_return(e_binop(
                            e_binop(e_str("'"), BinOp::Concat, e_var("escaped")),
                            BinOp::Concat,
                            e_str("'"),
                        )),
                    ],
                    vec![],
                    None,
                ),
                s_if(
                    e_call("is_array", vec![e_var("value")]),
                    vec![s_return(e_str("Array"))],
                    vec![],
                    None,
                ),
                s_if(
                    e_call("is_object", vec![e_var("value")]),
                    vec![
                        s_if(
                            e_is_unit_enum(e_var("value")),
                            vec![s_return(e_binop(
                                e_binop(
                                    e_call("get_class", vec![e_var("value")]),
                                    BinOp::Concat,
                                    e_str("::"),
                                ),
                                BinOp::Concat,
                                e_prop(e_var("value"), "name"),
                            ))],
                            vec![],
                            None,
                        ),
                        s_return(e_binop(
                            e_binop(
                                e_binop(e_str("Object("), BinOp::Concat, e_call("get_class", vec![e_var("value")])),
                                BinOp::Concat,
                                e_str(")"),
                            ),
                            BinOp::Concat,
                            e_str(""),
                        )),
                    ],
                    vec![],
                    None,
                ),
                s_if(
                    e_call("is_resource", vec![e_var("value")]),
                    vec![s_return(e_binop(
                        e_str("Resource id #"),
                        BinOp::Concat,
                        e_cast(CastType::String, e_call("get_resource_id", vec![e_var("value")])),
                    ))],
                    vec![],
                    None,
                ),
                s_return(e_str("NULL")),
            ])
            .build(),
        function("__elephc_error_args_format")
            .variadic("args", Some(t_mixed()))
            .returns(TypeExpr::Str)
            .body(vec![
                s_if(
                    e_not(e_call("ini_get", vec![e_str("error_include_args")])),
                    vec![s_return(e_str(""))],
                    vec![],
                    None,
                ),
                s_assign("parts", e_array(vec![])),
                s_foreach(
                    e_var("args"),
                    None,
                    "arg",
                    vec![s_array_push(
                        "parts",
                        e_call("__elephc_error_arg", vec![e_var("arg")]),
                    )],
                ),
                s_return(e_call("implode", vec![e_str(", "), e_var("parts")])),
            ])
            .build(),
        function("__elephc_error_args_begin")
            .variadic("args", Some(t_mixed()))
            .returns(TypeExpr::Void)
            .body(vec![
                s_global_var("__elephc_error_args"),
                s_assign(
                    "__elephc_error_args",
                    e_call(
                        "__elephc_error_args_format",
                        vec![e_spread(e_var("args"))],
                    ),
                ),
            ])
            .build(),
        function("__elephc_error_args_end")
            .returns(TypeExpr::Void)
            .body(vec![
                s_global_var("__elephc_error_args"),
                s_assign("__elephc_error_args", e_str("")),
                s_return_void(),
            ])
            .build(),
    ]
}

/// Prepends the 8.6 `error_include_args` formatter when the program uses a covered warning.
pub fn inject_if_used(
    program: Program,
    php_version: crate::php_version::PhpVersion,
    inventory: &mut crate::optimize::reachability::PreludeInventory,
) -> Program {
    if php_version < crate::php_version::PhpVersion::Php86 {
        return program;
    }
    let usage = crate::prelude_prune::usage::collect(&program);
    if !usage.references("file_get_contents")
        && !usage.references("fopen")
        && !usage.references("unlink")
        && !crate::stream_errors_prelude::requested(&usage)
    {
        return program;
    }
    let mut declarations = error_args_declarations();
    // The EIR lowering calls these directly, so the AST-only reachability pass cannot
    // discover the edges and would prune them before codegen.
    inventory.record_required_function("error_include_args", "__elephc_error_args_begin");
    inventory.record_required_function("error_include_args", "__elephc_error_args_end");
    inventory.record_required_function("error_include_args", "__elephc_error_args_format");
    inventory.record_program("error_include_args", &declarations);
    declarations.extend(program);
    declarations
}
