//! Purpose:
//! Implements connection settings, result diagnostics, field metadata and cursor operations.
//!
//! Called from:
//! - The pgsql prelude builder.
//!
//! Key details:
//! - Both single-field access and full-row fetch follow the upstream cursor rules.

use super::build::{error, external, handle, native, when, wrap_handle, CONN, RESULT};
use elephc_chopper::syntax::parser::ast::{BinOp, CType, CastType, Expr, Program, Stmt, TypeExpr};
use crate::synthetic_class::*;

/// Gets the connection supplied explicitly or selected by the default link.
fn link(value: Expr, caller: &str) -> Expr {
    e_call(
        "__elephc_pg_link",
        vec![value, e_str(&format!("pg_{caller}"))],
    )
}

/// Calls the native text metadata helper on the selected connection.
fn conn_text(op: &str, arg: Expr) -> Expr {
    native("conn_text", vec![handle("_conn"), e_str(op), arg])
}

/// Calls a native integral metadata operation on the selected result.
fn result_int(op: &str, row: Expr, field: Expr, name: Expr) -> Expr {
    native(
        "result_int",
        vec![handle("result"), e_str(op), row, field, name],
    )
}

/// Calls a native diagnostic or catalog lookup on the selected result.
fn result_text(op: &str, field: Expr) -> Expr {
    native("result_text", vec![handle("result"), e_str(op), field])
}

/// Constructs the public signature for a setting that accepts the implicit connection.
fn default_conn(name: &str) -> FunctionBuilder {
    function(name).param_default("connection", t_nullable(t_class(CONN)), e_null())
}

/// Implements connection string and integer information families.
fn connection_info() -> Program {
    let mut out = vec![];
    for op in [
        "dbname",
        "host",
        "port",
        "tty",
        "options",
        "client_encoding",
        "last_error",
    ] {
        let result = if op == "last_error" {
            e_call("rtrim", vec![native("error", vec![handle("_conn")])])
        } else {
            e_null_coalesce(conn_text(op, e_str("")), e_str(""))
        };
        out.push(
            default_conn(&format!("pg_{op}"))
                .returns(TypeExpr::Str)
                .body(vec![
                    s_assign("_conn", link(e_var("connection"), op)),
                    s_return(result),
                ])
                .build(),
        );
    }
    for op in [
        "connection_status",
        "transaction_status",
        "connection_reset",
        "ping",
    ] {
        let name = format!("pg_{op}");
        let decl = if op == "ping" {
            default_conn(&name)
        } else {
            function(&name).param("connection", t_class(CONN))
        };
        let boolean = matches!(op, "connection_reset" | "ping");
        let result = native(
            "conn_int",
            vec![handle("_conn"), e_str(op), e_int(0), e_str("")],
        );
        out.push(
            decl.returns(if boolean {
                TypeExpr::Bool
            } else {
                TypeExpr::Int
            })
            .body(vec![
                s_assign("_conn", link(e_var("connection"), op)),
                s_return(if boolean {
                    e_cast(CastType::Bool, result)
                } else {
                    result
                }),
            ])
            .build(),
        );
    }
    for op in ["version", "jit"] {
        let mut body = vec![
            s_assign("_conn", link(e_var("connection"), op)),
            s_assign("_info", e_array(vec![])),
        ];
        if op == "version" {
            body.extend([
                s_array_assign("_info", e_str("client"), e_const("PGSQL_LIBPQ_VERSION")),
                s_array_assign(
                    "_info",
                    e_str("protocol"),
                    native(
                        "conn_int",
                        vec![handle("_conn"), e_str("protocol"), e_int(0), e_str("")],
                    ),
                ),
                s_array_assign(
                    "_info",
                    e_str("server"),
                    conn_text("parameter_status", e_str("server_version")),
                ),
            ]);
            for key in [
                "server_encoding",
                "client_encoding",
                "is_superuser",
                "session_authorization",
                "DateStyle",
                "IntervalStyle",
                "TimeZone",
                "integer_datetimes",
                "standard_conforming_strings",
                "application_name",
            ] {
                body.push(s_array_assign(
                    "_info",
                    e_str(key),
                    conn_text("parameter_status", e_str(key)),
                ));
            }
        } else {
            for key in ["jit_provider", "jit"] {
                body.push(s_array_assign(
                    "_info",
                    e_str(key),
                    conn_text(key, e_str("")),
                ));
            }
        }
        body.push(s_return(e_var("_info")));
        out.push(
            default_conn(&format!("pg_{op}"))
                .returns(t_array())
                .body(body)
                .build(),
        );
    }
    for (op, arg, int_arg) in [
        ("set_client_encoding", "encoding", false),
        ("parameter_status", "name", false),
        ("set_error_verbosity", "verbosity", true),
    ] {
        let decl = function(&format!("pg_{op}"))
            .param_untyped("connection")
            .param_untyped_default(arg, e_null());
        let mut body = vec![s_if(
            e_instance_of(e_var("connection"), CONN),
            vec![
                s_assign("_conn", link(e_var("connection"), op)),
                s_assign(
                    "_value",
                    e_cast(
                        if int_arg {
                            CastType::Int
                        } else {
                            CastType::String
                        },
                        e_var(arg),
                    ),
                ),
            ],
            vec![],
            Some(vec![
                s_assign("_conn", link(e_null(), op)),
                s_assign(
                    "_value",
                    e_cast(
                        if int_arg {
                            CastType::Int
                        } else {
                            CastType::String
                        },
                        e_var("connection"),
                    ),
                ),
            ]),
        )];
        let result = if op == "parameter_status" {
            e_null_coalesce(
                conn_text(op, e_cast(CastType::String, e_var("_value"))),
                e_bool(false),
            )
        } else if int_arg {
            body.push(when(
                e_not(e_binop(
                    e_cast(CastType::Int, e_var("_value")),
                    BinOp::BitAnd,
                    e_int(3),
                )),
                vec![s_return(e_bool(false))],
            ));
            native(
                "conn_int",
                vec![
                    handle("_conn"),
                    e_str(op),
                    e_cast(CastType::Int, e_var("_value")),
                    e_str(""),
                ],
            )
        } else {
            native(
                "conn_int",
                vec![
                    handle("_conn"),
                    e_str(op),
                    e_int(0),
                    e_cast(CastType::String, e_var("_value")),
                ],
            )
        };
        body.push(s_return(result));
        out.push(decl.returns(t_mixed()).body(body).build());
    }
    out.extend([
        function("pg_set_error_context_visibility").param("connection", t_class(CONN)).param("visibility", TypeExpr::Int)
            .returns(TypeExpr::Int).body(vec![when(e_binop(e_binop(e_var("visibility"), BinOp::StrictNotEq, e_int(0)), BinOp::And,
                e_not(e_binop(e_var("visibility"), BinOp::BitAnd, e_int(3)))), vec![error("ValueError",
                "pg_set_error_context_visibility(): Argument #2 ($visibility) must be one of PGSQL_SHOW_CONTEXT_NEVER, PGSQL_SHOW_CONTEXT_ERRORS or PGSQL_SHOW_CONTEXT_ALWAYS")]),
                s_return(native("conn_int", vec![handle("connection"), e_str("set_error_context_visibility"), e_var("visibility"), e_str("")]))]).build(),
        function("pg_change_password").param("connection", t_class(CONN)).param("user", TypeExpr::Str).param("password", TypeExpr::Str)
            .returns(TypeExpr::Bool).body(vec![
                when(e_binop(e_var("user"), BinOp::StrictEq, e_str("")), vec![error("ValueError", "pg_change_password(): Argument #2 ($user) must not be empty")]),
                when(e_binop(e_var("password"), BinOp::StrictEq, e_str("")), vec![error("ValueError", "pg_change_password(): Argument #3 ($password) must not be empty")]),
                s_return(e_cast(CastType::Bool, native("change_password", vec![handle("connection"), e_var("user"), e_var("password")]))),
            ]).build(),
        function("pg_last_notice").param("connection", t_class(CONN)).param_default("mode",TypeExpr::Int,e_const("PGSQL_NOTICE_LAST"))
            .returns(t_mixed()).body(vec![
                s_assign("_id",handle("connection")),
                when(e_binop(e_var("mode"),BinOp::StrictEq,e_const("PGSQL_NOTICE_CLEAR")),vec![s_expr(native("notices",vec![e_var("_id"),e_int(1)])),s_return(e_bool(true))]),
                s_assign("_n",native("notices",vec![e_var("_id"),e_int(0)])),
                when(e_binop(e_var("mode"),BinOp::StrictEq,e_const("PGSQL_NOTICE_LAST")),vec![s_return(native("notice",vec![e_var("_id"),e_binop(e_var("_n"),BinOp::Sub,e_int(1))]))]),
                when(e_binop(e_var("mode"),BinOp::StrictNotEq,e_const("PGSQL_NOTICE_ALL")),vec![error("ValueError","pg_last_notice(): Argument #2 ($mode) must be one of PGSQL_NOTICE_LAST, PGSQL_NOTICE_ALL, or PGSQL_NOTICE_CLEAR")]),
                s_assign("_out",e_array(vec![])),s_assign("_i",e_int(0)),s_while(e_binop(e_var("_i"),BinOp::Lt,e_var("_n")),vec![
                    s_array_push("_out",native("notice",vec![e_var("_id"),e_var("_i")])),s_assign("_i",e_binop(e_var("_i"),BinOp::Add,e_int(1)))]),s_return(e_var("_out"))
            ]).build(),
    ]);
    out
}

/// Overloaded field selectors identify the position supplied by the caller.
fn selector_error(message: &str) -> Stmt {
    s_throw(e_new_fq(
        "ValueError",
        vec![e_concat_all(vec![
            e_str("Argument #"),
            e_call("func_num_args", vec![]),
            e_str(message),
        ])],
    ))
}

/// Raises an argument error before libpq sees an invalid column offset.
fn validate_field(name: &str, index: usize) -> Vec<Stmt> {
    vec![
        when(e_binop(e_var("_field"),BinOp::Lt,e_int(0)),vec![error("ValueError",&format!("{name}(): Argument #{index} ($field) must be greater than or equal to 0"))]),
        when(e_binop(e_var("_field"),BinOp::GtEq,native("fields",vec![handle("result")])),vec![error("ValueError",&format!("{name}(): Argument #{index} ($field) must be less than the number of fields for this result set"))]),
    ]
}

/// Builds field accessors, including the named and positional cell overloads.
fn field_info() -> Program {
    let mut out = vec![];
    for op in [
        "field_table",
        "field_name",
        "field_size",
        "field_type",
        "field_type_oid",
        "field_num",
    ] {
        let name = format!("pg_{op}");
        let mut decl = function(&name).param("result", t_class(RESULT));
        if op == "field_num" {
            out.push(
                decl.param("field", TypeExpr::Str)
                    .returns(TypeExpr::Int)
                    .returning(result_int(op, e_int(0), e_int(0), e_var("field")))
                    .build(),
            );
            continue;
        }
        decl = decl.param("field", TypeExpr::Int);
        let mut body = vec![s_assign("_field", e_var("field"))];
        body.extend(validate_field(&name, 2));
        let value = match op {
            "field_table" => {
                decl = decl.param_default("oid_only", TypeExpr::Bool, e_bool(false));
                body.push(s_assign(
                    "_oid",
                    result_int(op, e_int(0), e_var("field"), e_str("")),
                ));
                body.push(when(e_not(e_var("_oid")), vec![s_return(e_bool(false))]));
                body.push(when(e_var("oid_only"), vec![s_return(e_var("_oid"))]));
                e_null_coalesce(result_text(op, e_var("field")), e_bool(false))
            }
            "field_name" => native("field_name", vec![handle("result"), e_var("field")]),
            "field_type" => e_null_coalesce(result_text(op, e_var("field")), e_str("")),
            _ => result_int(op, e_int(0), e_var("field"), e_str("")),
        };
        body.push(s_return(value));
        out.push(decl.returns(t_mixed()).body(body).build());
    }
    for op in ["fetch_result", "field_prtlen", "field_is_null"] {
        let name = format!("pg_{op}");
        let mut body = vec![
            s_assign(
                "_short",
                e_binop(e_call("func_num_args", vec![]), BinOp::StrictEq, e_int(2)),
            ),
            s_assign(
                "_selector",
                e_ternary(e_var("_short"), e_var("row"), e_var("field")),
            ),
            s_assign(
                "_current",
                e_binop(
                    e_var("_short"),
                    BinOp::Or,
                    e_binop(e_var("row"), BinOp::StrictEq, e_null()),
                ),
            ),
            s_assign(
                "_row",
                e_ternary(
                    e_var("_current"),
                    e_prop(e_var("result"), "__elephc_row"),
                    e_cast(CastType::Int, e_var("row")),
                ),
            ),
            when(
                e_binop(e_var("_row"), BinOp::Lt, e_int(0)),
                vec![s_throw(e_new_fq("ValueError", vec![e_concat(
                    super::build::public_function_name(),
                    e_str("(): Argument #2 ($row) must be greater than or equal to 0"),
                )]))],
            ),
            when(
                e_binop(
                    e_var("_row"),
                    BinOp::GtEq,
                    native("rows", vec![handle("result")]),
                ),
                super::build::row_out_of_bounds(e_not(e_var("_current"))),
            ),
        ];
        let caller = super::build::public_function_name();
        body.insert(0, when(e_binop(
            e_binop(e_const("PHP_VERSION_ID"), BinOp::GtEq, e_int(80400)), BinOp::And,
            e_binop(e_binop(e_call("func_num_args",vec![]),BinOp::StrictEq,e_int(2)), BinOp::And,
                e_binop(caller,BinOp::StrictEq,e_str(&name)))),
            vec![s_expr(e_call("__elephc_builtin_deprecated",vec![e_str(&format!("Calling {name}() with 2 arguments is deprecated, use the 3-parameter signature with a null $row parameter instead"))]))]));
        if op == "fetch_result" {
            body.push(when(
                e_var("_current"),
                vec![s_prop_assign(
                    e_var("result"),
                    "__elephc_row",
                    e_binop(e_var("_row"), BinOp::Add, e_int(1)),
                )],
            ));
        }
        body.push(s_if(
            e_call("is_string", vec![e_var("_selector")]),
            vec![
                s_assign(
                    "_field",
                    result_int(
                        "field_num",
                        e_int(0),
                        e_int(0),
                        e_cast(CastType::String, e_var("_selector")),
                    ),
                ),
                when(
                    e_binop(e_var("_field"), BinOp::Lt, e_int(0)),
                    vec![selector_error(" must be a field name from this result set")],
                ),
            ],
            vec![],
            Some(vec![s_assign(
                "_field",
                e_cast(CastType::Int, e_var("_selector")),
            )]),
        ));
        body.push(when(
            e_binop(e_var("_field"), BinOp::Lt, e_int(0)),
            vec![selector_error(" must be greater than or equal to 0")],
        ));
        body.push(when(
            e_binop(
                e_var("_field"),
                BinOp::GtEq,
                native("fields", vec![handle("result")]),
            ),
            vec![selector_error(
                " must be less than the number of fields for this result set",
            )],
        ));
        let cell = if op == "fetch_result" {
            native(
                "value",
                vec![handle("result"), e_var("_row"), e_var("_field")],
            )
        } else {
            result_int(op, e_var("_row"), e_var("_field"), e_str(""))
        };
        body.push(s_return(cell));
        out.push(
            function(&name)
                .param("result", t_class(RESULT))
                .param_untyped("row")
                .param_untyped_default("field", e_null())
                .returns(t_mixed())
                .body(body)
                .build(),
        );
    }
    out
}

/// Builds one statement with a temporary that contains all requested rows.
fn fetch_all(columns: bool) -> Stmt {
    let (name, arg, default) = if columns {
        ("pg_fetch_all_columns", "field", e_int(0))
    } else {
        ("pg_fetch_all", "mode", e_const("PGSQL_ASSOC"))
    };
    let mut body = vec![
        s_assign("_out", e_array(vec![])),
        s_assign("_n", native("rows", vec![handle("result")])),
        s_assign("_i", e_int(0)),
    ];
    let value = if columns {
        body.push(s_assign("_field", e_var("field")));
        body.extend(validate_field(name, 2));
        native("value", vec![handle("result"), e_var("_i"), e_var("field")])
    } else {
        body.insert(0, when(e_not(e_binop(e_var("mode"), BinOp::BitAnd, e_int(3))),
            vec![error("ValueError", "pg_fetch_all(): Argument #2 ($mode) must be one of PGSQL_ASSOC, PGSQL_NUM, or PGSQL_BOTH")]));
        body.push(s_assign("_saved", e_prop(e_var("result"), "__elephc_row")));
        e_call(
            "pg_fetch_array",
            vec![e_var("result"), e_var("_i"), e_var("mode")],
        )
    };
    body.push(s_while(
        e_binop(e_var("_i"), BinOp::Lt, e_var("_n")),
        vec![
            s_array_push("_out", value),
            s_assign("_i", e_binop(e_var("_i"), BinOp::Add, e_int(1))),
        ],
    ));
    if !columns {
        body.push(s_prop_assign(
            e_var("result"),
            "__elephc_row",
            e_var("_saved"),
        ));
    }
    body.push(s_return(e_var("_out")));
    function(name)
        .param("result", t_class(RESULT))
        .param_default(arg, TypeExpr::Int, default)
        .returns(t_array())
        .body(body)
        .build()
}

/// Constructs result and connection metadata declarations.
pub fn declarations() -> Program {
    use CType::{Int, NullableStr, Str};
    let mut out = vec![
        external(
            "conn_text",
            &[("handle", Int), ("operation", Str), ("value", Str)],
            NullableStr,
        ),
        external(
            "conn_int",
            &[
                ("handle", Int),
                ("operation", Str),
                ("number", Int),
                ("text", Str),
            ],
            Int,
        ),
        external(
            "result_int",
            &[
                ("handle", Int),
                ("operation", Str),
                ("row", Int),
                ("field", Int),
                ("name", Str),
            ],
            Int,
        ),
        external(
            "result_text",
            &[("handle", Int), ("operation", Str), ("field", Int)],
            NullableStr,
        ),
        external("notices", &[("handle", Int), ("clear", Int)], Int),
        external("notice", &[("handle", Int), ("index", Int)], Str),
        external(
            "change_password",
            &[("handle", Int), ("user", Str), ("password", Str)],
            Int,
        ),
        external(
            "statement",
            &[
                ("handle", Int),
                ("operation", Str),
                ("name", Str),
                ("data", Str),
            ],
            Int,
        ),
        fetch_all(true),
        fetch_all(false),
        function("pg_result_seek")
            .param("result", t_class(RESULT))
            .param("row", TypeExpr::Int)
            .returns(TypeExpr::Bool)
            .body(vec![
                when(
                    e_binop(
                        e_binop(e_var("row"), BinOp::Lt, e_int(0)),
                        BinOp::Or,
                        e_binop(
                            e_var("row"),
                            BinOp::GtEq,
                            native("rows", vec![handle("result")]),
                        ),
                    ),
                    vec![s_return(e_bool(false))],
                ),
                s_prop_assign(e_var("result"), "__elephc_row", e_var("row")),
                s_return(e_bool(true)),
            ])
            .build(),
    ];
    for op in [
        "result_status",
        "result_error",
        "result_error_field",
        "affected_rows",
        "last_oid",
        "result_memory_size",
    ] {
        let mut decl = function(&format!("pg_{op}")).param("result", t_class(RESULT));
        let mut body = vec![];
        let ret = match op {
            "result_error_field" => {
                decl = decl.param("field_code", TypeExpr::Int);
                result_text(op, e_var("field_code"))
            }
            "result_error" => result_text(op, e_int(0)),
            "result_status" => {
                decl = decl.param_default("mode", TypeExpr::Int, e_const("PGSQL_STATUS_LONG"));
                body.push(when(
                    e_binop(
                        e_var("mode"),
                        BinOp::StrictEq,
                        e_const("PGSQL_STATUS_STRING"),
                    ),
                    vec![s_return(result_text(op, e_int(0)))],
                ));
                body.push(when(e_binop(e_var("mode"),BinOp::StrictNotEq,e_const("PGSQL_STATUS_LONG")),vec![error("ValueError","pg_result_status(): Argument #2 ($mode) must be either PGSQL_STATUS_LONG or PGSQL_STATUS_STRING")]));
                result_int(op, e_int(0), e_int(0), e_str(""))
            }
            "last_oid" => {
                body.push(s_assign(
                    "_oid",
                    result_int(op, e_int(0), e_int(0), e_str("")),
                ));
                e_ternary(e_var("_oid"), e_var("_oid"), e_bool(false))
            }
            _ => result_int(op, e_int(0), e_int(0), e_str("")),
        };
        body.push(s_return(ret));
        out.push(decl.returns(t_mixed()).body(body).build());
    }
    for op in ["prepare", "execute", "close_stmt"] {
        let mut decl = function(&format!("pg_{op}"));
        let mut body = vec![];
        let data = if op == "close_stmt" {
            decl = decl
                .param("connection", t_class(CONN))
                .param("statement_name", TypeExpr::Str);
            body.push(s_assign("_conn", link(e_var("connection"), op)));
            body.push(s_assign("_name", e_var("statement_name")));
            body.push(when(
                e_binop(e_var("_name"), BinOp::StrictEq, e_str("")),
                vec![error(
                    "ValueError",
                    "pg_close_stmt(): Argument #2 ($statement_name) must not be empty",
                )],
            ));
            e_str("")
        } else {
            let arg = if op == "prepare" { "query" } else { "params" };
            decl = decl
                .param_untyped("connection")
                .param_untyped("statement_name")
                .param_untyped_default(arg, e_null());
            let data = |value: Expr| {
                if op == "prepare" {
                    e_cast(CastType::String, value)
                } else {
                    e_call(
                        "__elephc_pg_parameter_frame",
                        vec![e_cast(CastType::Array, value)],
                    )
                }
            };
            body.push(s_if(
                e_instance_of(e_var("connection"), CONN),
                vec![
                    s_assign("_conn", link(e_var("connection"), op)),
                    s_assign("_name", e_cast(CastType::String, e_var("statement_name"))),
                    s_assign("_data", data(e_var(arg))),
                ],
                vec![],
                Some(vec![
                    s_assign("_conn", link(e_null(), op)),
                    s_assign("_name", e_cast(CastType::String, e_var("connection"))),
                    s_assign("_data", data(e_var("statement_name"))),
                ]),
            ));
            e_var("_data")
        };
        if op != "close_stmt" {
            body.extend(super::build::sync_ready(&format!("pg_{op}")));
        }
        body.push(s_assign(
            "_id",
            native(
                "statement",
                vec![handle("_conn"), e_str(op), e_var("_name"), data],
            ),
        ));
        let mut failure = Vec::new();
        if op != "close_stmt" {
            failure.push(s_expr(e_call(
                "__elephc_builtin_warning",
                vec![e_concat(
                    e_str(&format!("pg_{op}(): Query failed: ")),
                    e_call("rtrim", vec![native("error", vec![handle("_conn")])]),
                )],
            )));
        }
        failure.push(s_return(e_bool(false)));
        body.push(when(e_not(e_var("_id")), failure));
        body.push(s_return(wrap_handle(RESULT)));
        out.push(
            decl.returns(TypeExpr::Union(vec![t_class(RESULT), TypeExpr::False]))
                .body(body)
                .build(),
        );
    }
    out.extend(connection_info());
    out.extend(field_info());
    out
}
