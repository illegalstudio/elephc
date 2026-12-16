//! Purpose:
//! Builds pg_convert and the four catalog-aware DML functions.
//!
//! Called from:
//! - The relational prelude builder.
//!
//! Key details:
//! - Executing and returning SQL use the same converted values and column identifiers.

use super::*;

#[path = "relational_conversion.rs"]
mod values;

const CONVERSION: i64 = 14;
const NO_CONV: i64 = 256;
const EXEC: i64 = 512;
const ASYNC: i64 = 1024;
const STRING: i64 = 2048;
const ESCAPE: i64 = 4096;

/// Tests a PHP DML flag word.
fn flags(mask: i64) -> Expr {
    e_binop(e_var("flags"), BinOp::BitAnd, e_int(mask))
}

/// Rejects bits outside the specified public API's accepted mask.
fn check_flags(name: &str, number: u8, mask: i64) -> Stmt {
    let choices = if name == "pg_convert" {
        "PGSQL_CONV_IGNORE_DEFAULT, PGSQL_CONV_FORCE_NULL, and PGSQL_CONV_IGNORE_NOT_NULL"
    } else {
        "PGSQL_CONV_FORCE_NULL, PGSQL_DML_NO_CONV, PGSQL_DML_ESCAPE, PGSQL_DML_EXEC, PGSQL_DML_ASYNC, and PGSQL_DML_STRING"
    };
    when(
        flags(!mask),
        vec![error(
            "ValueError",
            &format!("{name}(): Argument #{number} ($flags) must be a valid bit mask of {choices}"),
        )],
    )
}

/// Rejects numeric keys, including numeric strings which PHP stores as integers.
fn string_key() -> Stmt {
    when(
        e_not(e_call("is_string", vec![e_var("_field")])),
        vec![error(
            "ValueError",
            "Array of values must be an associative array with string keys",
        )],
    )
}

/// Raises a PHP exception with the field and operation in its message.
fn raise(name: &str, parts: Vec<Expr>) -> Stmt {
    s_throw(e_new_fq(name, vec![e_concat_all(parts)]))
}

/// Builds SQL column lists, value lists and assignment lists in input order.
fn sql_parts() -> Stmt {
    let joined = |delimiter: &str, var: &str| e_call("implode", vec![e_str(delimiter), e_var(var)]);
    function("__elephc_pg_dml_parts")
        .param("connection", t_class(CONN))
        .param("table_name", TypeExpr::Str)
        .param("values", t_array())
        .param("flags", TypeExpr::Int)
        .param("operation", TypeExpr::Str)
        .param("conditions", TypeExpr::Bool)
        .returns(array_result())
        .body(vec![
            s_assign("_id", handle("connection")),
            when(
                e_binop(
                    e_not(flags(NO_CONV | ESCAPE)),
                    BinOp::And,
                    e_call("count", vec![e_var("values")]),
                ),
                vec![
                    s_assign(
                        "_converted",
                        e_call(
                            "__elephc_pg_convert_values",
                            vec![
                                e_var("connection"),
                                e_var("table_name"),
                                e_var("values"),
                                flags(CONVERSION),
                                e_var("operation"),
                            ],
                        ),
                    ),
                    when(
                        eq(e_var("_converted"), e_bool(false)),
                        vec![s_return(e_bool(false))],
                    ),
                    s_assign("values", e_cast(CastType::Array, e_var("_converted"))),
                ],
            ),
            s_assign("_keys", e_array(vec![])),
            s_assign("_tokens", e_array(vec![])),
            s_assign("_assignments", e_array(vec![])),
            s_foreach(
                e_var("values"),
                Some("_field"),
                "_value",
                vec![
                    string_key(),
                    s_assign("_key", e_var("_field")),
                    when(
                        flags(ESCAPE),
                        vec![
                            s_assign("_escaped_key", quote(e_var("_id"), 3, e_var("_field"))),
                            when(eq(e_var("_escaped_key"), e_null()), vec![s_return(e_bool(false))]),
                            s_assign("_key", e_cast(CastType::String, e_var("_escaped_key"))),
                        ],
                    ),
                    s_if(
                        e_call("is_string", vec![e_var("_value")]),
                        vec![
                            s_assign("_token", e_var("_value")),
                            when(
                                flags(ESCAPE),
                                vec![
                                    s_assign("_quoted", quote(e_var("_id"), 0, e_var("_value"))),
                                    when(eq(e_var("_quoted"), e_null()), vec![s_return(e_bool(false))]),
                                    s_assign(
                                        "_token",
                                        e_concat_all(vec![e_str("'"), e_var("_quoted"), e_str("'")]),
                                    ),
                                ],
                            ),
                        ],
                        vec![
                            (
                                e_call("is_int", vec![e_var("_value")]),
                                vec![s_assign("_token", e_cast(CastType::String, e_var("_value")))],
                            ),
                            (
                                e_call("is_float", vec![e_var("_value")]),
                                vec![s_assign(
                                    "_token",
                                    e_call("sprintf", vec![e_str("%F"), e_var("_value")]),
                                )],
                            ),
                            (
                                eq(e_var("_value"), e_null()),
                                vec![s_assign("_token", e_str("NULL"))],
                            ),
                        ],
                        Some(vec![raise(
                            "TypeError",
                            vec![
                                e_str("Value must be of type string|int|float|null, "),
                                value_type("_value"),
                                e_str(" given"),
                            ],
                        )]),
                    ),
                    s_assign(
                        "_op",
                        e_ternary(
                            e_binop(
                                e_var("conditions"),
                                BinOp::And,
                                eq(e_var("_value"), e_str("NULL")),
                            ),
                            e_str(" IS "),
                            e_str("="),
                        ),
                    ),
                    s_array_push("_keys", e_var("_key")),
                    s_array_push("_tokens", e_var("_token")),
                    s_array_push(
                        "_assignments",
                        e_concat_all(vec![e_var("_key"), e_var("_op"), e_var("_token")]),
                    ),
                ],
            ),
            s_return(e_array(vec![
                joined(",", "_keys"),
                joined(",", "_tokens"),
                e_call(
                    "implode",
                    vec![
                        e_ternary(e_var("conditions"), e_str(" AND "), e_str(",")),
                        e_var("_assignments"),
                    ],
                ),
            ])),
        ])
        .build()
}

/// Removes pending query results before conversion or DML, preserving the caller's notice.
fn flush_pending(name: &str) -> Vec<Stmt> {
    vec![
        s_assign("_pending", native("sync_ready", vec![handle("connection")])),
        when(e_binop(e_var("_pending"), BinOp::Lt, e_int(0)), vec![s_return(e_bool(false))]),
        when(
            e_var("_pending"),
            vec![s_expr(e_call(
                "__elephc_builtin_notice",
                vec![e_str(&format!("{name}(): Detected unhandled result(s) in connection"))],
            ))],
        ),
    ]
}

/// Runs a generated statement and reports a failure under the calling PHP function.
fn execute() -> Stmt {
    function("__elephc_pg_dml_exec")
        .param("connection", t_class(CONN))
        .param("sql", TypeExpr::Str)
        .param("operation", TypeExpr::Str)
        .param("insert_result", TypeExpr::Bool)
        .returns(TypeExpr::Union(vec![t_class(RESULT), TypeExpr::False]))
        .body(vec![
            s_assign("_conn_id", handle("connection")),
            s_assign(
                "_id",
                native("exec", vec![e_var("_conn_id"), e_var("sql"), e_str(""), e_int(0)]),
            ),
            when(
                e_not(e_var("_id")),
                vec![
                    s_if(
                        eq(e_var("operation"), e_str("pg_select")),
                        vec![s_expr(e_call(
                            "__elephc_builtin_notice",
                            vec![e_concat_all(vec![
                                e_str("pg_select(): Failed to execute '"),
                                e_var("sql"),
                                e_str("'"),
                            ])],
                        ))],
                        vec![],
                        Some(vec![
                            s_assign("_message", native("error", vec![e_var("_conn_id")])),
                            s_expr(e_call(
                                "__elephc_builtin_warning",
                                vec![e_concat_all(vec![
                                    e_var("operation"),
                                    e_str("(): "),
                                    e_ternary(
                                        e_var("insert_result"),
                                        e_concat(
                                            e_str("Query failed: "),
                                            e_call("rtrim", vec![e_var("_message")]),
                                        ),
                                        e_var("_message"),
                                    ),
                                ])],
                            )),
                        ]),
                    ),
                    s_return(e_bool(false)),
                ],
            ),
            s_return(wrap_handle(RESULT)),
        ])
        .build()
}

/// Generates one statement and implements its operation-specific return policy.
fn dml(name: &str) -> Stmt {
    let insert = name == "pg_insert";
    let select = name == "pg_select";
    let update = name == "pg_update";
    let mut decl = function(name)
        .param("connection", t_class(CONN))
        .param("table_name", TypeExpr::Str);
    if update || insert {
        decl = decl.param("values", t_array());
    }
    if select {
        decl = decl.param_default("conditions", t_array(), e_array(vec![]));
    } else if !insert {
        decl = decl.param("conditions", t_array());
    }
    decl = decl.param_default("flags", TypeExpr::Int, e_int(EXEC));
    if select {
        decl = decl.param_default("mode", TypeExpr::Int, e_int(1));
    }
    let mut body = table_guards(name);
    let mask = NO_CONV
        | EXEC
        | STRING
        | ESCAPE
        | if insert || select { ASYNC } else { 0 }
        | if update || insert { CONVERSION } else { 4 };
    body.push(check_flags(name, if update { 5 } else { 4 }, mask));
    if select {
        body.push(when(
            e_not(e_binop(e_var("mode"), BinOp::BitAnd, e_int(3))),
            vec![error(
                "ValueError",
                "pg_select(): Argument #5 ($mode) must be one of PGSQL_ASSOC, PGSQL_NUM, or PGSQL_BOTH",
            )],
        ));
    }
    body.extend(flush_pending(name));
    body.extend([
        s_assign("_id", handle("connection")),
        s_assign("_parts", e_array(vec![])),
        s_foreach(
            e_call("explode", vec![e_str("."), e_var("table_name"), e_int(2)]),
            None,
            "_part",
            vec![
                s_assign("_quoted", quote(e_var("_id"), 5, e_var("_part"))),
                when(eq(e_var("_quoted"), e_null()), vec![s_return(e_bool(false))]),
                s_array_push("_parts", e_var("_quoted")),
            ],
        ),
        s_assign("_table", e_call("implode", vec![e_str("."), e_var("_parts")])),
    ]);
    for (var, out) in [("values", "_data"), ("conditions", "_where")] {
        if (var == "values" && !(insert || update)) || (var == "conditions" && insert) {
            continue;
        }
        if !insert && !select {
            body.push(when(
                e_not(e_call("count", vec![e_var(var)])),
                vec![s_return(e_bool(false))],
            ));
        }
        body.extend([
            s_assign(
                out,
                e_call(
                    "__elephc_pg_dml_parts",
                    vec![
                        e_var("connection"),
                        e_var("table_name"),
                        e_var(var),
                        e_var("flags"),
                        e_str(name),
                        e_bool(var == "conditions"),
                    ],
                ),
            ),
            when(eq(e_var(out), e_bool(false)), vec![s_return(e_bool(false))]),
        ]);
    }
    let part = |var: &str, i| e_index(e_var(var), e_int(i));
    let sql = match name {
        "pg_insert" => e_concat_all(vec![
            e_str("INSERT INTO "),
            e_var("_table"),
            e_ternary(
                e_not(e_call("count", vec![e_var("values")])),
                e_str(" DEFAULT VALUES"),
                e_concat_all(vec![
                    e_str(" ("),
                    part("_data", 0),
                    e_str(") VALUES ("),
                    part("_data", 1),
                    e_str(");"),
                ]),
            ),
        ]),
        "pg_update" => e_concat_all(vec![
            e_str("UPDATE "),
            e_var("_table"),
            e_str(" SET "),
            part("_data", 2),
            e_str(" WHERE "),
            part("_where", 2),
            e_str(";"),
        ]),
        "pg_delete" => e_concat_all(vec![
            e_str("DELETE FROM "),
            e_var("_table"),
            e_str(" WHERE "),
            part("_where", 2),
            e_str(";"),
        ]),
        _ => e_concat_all(vec![
            e_str("SELECT * FROM "),
            e_var("_table"),
            e_ternary(
                e_call("count", vec![e_var("conditions")]),
                e_concat(e_str(" WHERE "), part("_where", 2)),
                e_str(""),
            ),
            e_str(";"),
        ]),
    };
    body.push(s_assign("_sql", sql));
    let query = |insert_result| {
        e_call(
            "__elephc_pg_dml_exec",
            vec![
                e_var("connection"),
                e_var("_sql"),
                e_str(name),
                e_bool(insert_result),
            ],
        )
    };
    if select {
        body.extend([
            s_assign("_res", query(false)),
            when(
                e_not(e_instance_of(e_var("_res"), RESULT)),
                vec![s_return(e_bool(false))],
            ),
            when(flags(STRING), vec![s_return(e_var("_sql"))]),
            s_assign("_out", e_array(vec![])),
            s_assign("_rid", handle("_res")),
            s_assign("_rows", native("rows", vec![e_var("_rid")])),
            s_assign("_fields", native("fields", vec![e_var("_rid")])),
            s_assign("_row", e_int(0)),
            s_while(
                e_binop(e_var("_row"), BinOp::Lt, e_var("_rows")),
                vec![
                    s_assign("_record", e_array(vec![])),
                    s_assign("_col", e_int(0)),
                    s_while(
                        e_binop(e_var("_col"), BinOp::Lt, e_var("_fields")),
                        vec![
                            s_assign(
                                "_cell",
                                native("value", vec![e_var("_rid"), e_var("_row"), e_var("_col")]),
                            ),
                            when(
                                e_binop(e_var("mode"), BinOp::BitAnd, e_int(1)),
                                vec![s_array_assign(
                                    "_record",
                                    native("field_name", vec![e_var("_rid"), e_var("_col")]),
                                    e_var("_cell"),
                                )],
                            ),
                            when(
                                e_binop(e_var("mode"), BinOp::BitAnd, e_int(2)),
                                vec![s_array_push("_record", e_var("_cell"))],
                            ),
                            s_assign("_col", e_binop(e_var("_col"), BinOp::Add, e_int(1))),
                        ],
                    ),
                    s_array_push("_out", e_var("_record")),
                    s_assign("_row", e_binop(e_var("_row"), BinOp::Add, e_int(1))),
                ],
            ),
            s_return(e_var("_out")),
        ]);
    } else {
        if insert {
            // With both execution flags, ext/pgsql runs the helper's command before
            // issuing the separate query whose result handle is returned.
            body.push(when(
                flags(EXEC),
                vec![
                    when(flags(ASYNC), vec![s_expr(query(false))]),
                    s_return(query(true)),
                ],
            ));
        }
        body.extend([
            s_assign("_ok", e_bool(false)),
            when(
                flags(if insert { ASYNC } else { EXEC }),
                vec![
                    s_assign("_r", query(false)),
                    s_assign("_ok", e_instance_of(e_var("_r"), RESULT)),
                ],
            ),
            when(flags(STRING), vec![s_return(e_var("_sql"))]),
            s_return(e_var("_ok")),
        ]);
    }
    let result = if select {
        vec![t_array(), TypeExpr::Str, TypeExpr::False]
    } else if insert {
        vec![t_class(RESULT), TypeExpr::Str, TypeExpr::Bool]
    } else {
        vec![TypeExpr::Str, TypeExpr::Bool]
    };
    decl.returns(TypeExpr::Union(result)).body(body).build()
}

/// Emits shared conversion helpers and the five public functions.
pub(super) fn declarations() -> Program {
    let mut body = table_guards("pg_convert");
    body.push(check_flags("pg_convert", 4, CONVERSION));
    body.extend(flush_pending("pg_convert"));
    body.push(s_return(e_call(
        "__elephc_pg_convert_values",
        vec![
            e_var("connection"),
            e_var("table_name"),
            e_var("values"),
            e_var("flags"),
            e_str("pg_convert"),
        ],
    )));
    vec![
        values::conversion(),
        sql_parts(),
        execute(),
        function("pg_convert")
            .param("connection", t_class(CONN))
            .param("table_name", TypeExpr::Str)
            .param("values", t_array())
            .param_default("flags", TypeExpr::Int, e_int(0))
            .returns(array_result())
            .body(body)
            .build(),
        dml("pg_insert"),
        dml("pg_update"),
        dml("pg_delete"),
        dml("pg_select"),
    ]
}
