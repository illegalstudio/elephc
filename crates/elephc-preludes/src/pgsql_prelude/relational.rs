//! Purpose:
//! Builds the ext/pgsql escaping and catalog inspection functions.
//!
//! Called from:
//! - The pgsql prelude builder.
//!
//! Key details:
//! - Metadata and DML use the same identifier and value conversion rules.

use super::build::{error, external, handle, native, when, wrap_handle, CONN, RESULT};
use elephc_chopper::syntax::parser::ast::{BinOp, CType, CastType, Expr, Program, Stmt, TypeExpr};
use crate::synthetic_class::*;

#[path = "relational_dml.rs"]
mod dml;

/// SQL conversion and catalog inspection return arrays or false on a database error.
fn array_result() -> TypeExpr {
    TypeExpr::Union(vec![t_array(), TypeExpr::False])
}

/// Builds a strict comparison against a PHP scalar.
fn eq(left: Expr, right: Expr) -> Expr {
    e_binop(left, BinOp::StrictEq, right)
}

/// Extracts a field by its PHP array key.
fn field(array: &str, key: &str) -> Expr {
    e_index(e_var(array), e_str(key))
}

/// Sends a length-preserving binary representation to the C ABI.
fn bytes(text: Expr) -> Expr {
    e_call("bin2hex", vec![text])
}

/// Converts PHP's gettype spelling into the value name used in ext/pgsql errors.
pub fn value_type(value: &str) -> Expr {
    let test = |name| e_call(name, vec![e_var(value)]);
    e_ternary(
        test("is_object"),
        test("get_class"),
        e_ternary(
            test("is_bool"),
            e_ternary(
                e_binop(e_const("PHP_VERSION_ID"), BinOp::Lt, e_int(80300)),
                e_str("bool"),
                e_ternary(e_var(value), e_str("true"), e_str("false")),
            ),
            e_ternary(
                test("is_int"),
                e_str("int"),
                e_ternary(
                    test("is_float"),
                    e_str("float"),
                    e_ternary(eq(e_var(value), e_null()), e_str("null"), test("gettype")),
                ),
            ),
        ),
    )
}

/// Quoting is always done by libpq in the active client encoding.
fn quote(id: Expr, mode: i64, text: Expr) -> Expr {
    native("escape", vec![id, e_int(mode), bytes(text)])
}

/// Emits the warning or notice observed by PHP callers and returns failure.
fn failure(message: Expr, diagnostic: &str) -> Vec<Stmt> {
    vec![s_expr(e_call(diagnostic, vec![message])), s_return(e_bool(false))]
}

/// Validates the table name before passing it to libpq's C-string operations.
fn table_guards(name: &str) -> Vec<Stmt> {
    vec![
        when(
            eq(e_var("table_name"), e_str("")),
            vec![error(
                "ValueError",
                &format!("{name}(): Argument #2 ($table_name) must not be empty"),
            )],
        ),
        when(
            e_binop(
                e_call("strpos", vec![e_var("table_name"), e_str("\0")]),
                BinOp::StrictNotEq,
                e_bool(false),
            ),
            vec![error(
                "ValueError",
                &format!("{name}(): Argument #2 ($table_name) must not contain any null bytes"),
            )],
        ),
    ]
}

/// The single-string overload uses libpq's connection-free string or bytea
/// escaping if the application has no default connection.
fn escape_wrapper(name: &str, mode: i64) -> Stmt {
    let mut implicit = vec![
        when(
            e_binop(
                e_call("is_array", vec![e_var("connection")]),
                BinOp::Or,
                e_call("is_object", vec![e_var("connection")]),
            ),
            vec![s_throw(e_new_fq(
                "TypeError",
                vec![e_concat_all(vec![
                    e_str(&format!(
                        "{name}(): Argument #1 ($connection) must be of type string, "
                    )),
                    value_type("connection"),
                    e_str(" given"),
                ])],
            ))],
        ),
        s_assign("string", e_cast(CastType::String, e_var("connection"))),
        when(
            e_binop(e_const("PHP_VERSION_ID"), BinOp::GtEq, e_int(80100)),
            vec![s_expr(e_call(
                "__elephc_builtin_deprecated",
                vec![e_str(&format!(
                    "{name}(): Automatic fetching of PostgreSQL connection is deprecated"
                ))],
            ))],
        ),
    ];
    if mode < 2 {
        implicit.extend([
            s_global("__elephc_pg_default"),
            s_assign("_id", e_int(0)),
            when(
                e_instance_of(e_var("__elephc_pg_default"), CONN),
                vec![s_assign("_id", handle("__elephc_pg_default"))],
            ),
        ]);
    } else {
        implicit.extend([
            s_assign("_conn", e_call("__elephc_pg_link", vec![e_null()])),
            s_assign("_id", handle("_conn")),
        ]);
    }
    let rejected = if mode < 2 {
        vec![error("ValueError", &format!("{name}(): Escaping string failed"))]
    } else {
        failure(
            e_str(&format!("{name}(): Failed to escape")),
            "__elephc_builtin_warning",
        )
    };
    let ret = if mode < 2 {
        TypeExpr::Str
    } else {
        TypeExpr::Union(vec![TypeExpr::Str, TypeExpr::False])
    };
    function(name)
        .param_untyped("connection")
        .param_default("string", TypeExpr::Str, e_str(""))
        .returns(ret)
        .body(vec![
            s_if(
                eq(e_call("func_num_args", vec![]), e_int(1)),
                implicit,
                vec![],
                Some(vec![
                    when(
                        e_not(e_instance_of(e_var("connection"), CONN)),
                        vec![s_throw(e_new_fq(
                            "TypeError",
                            vec![e_concat_all(vec![
                                e_str(&format!(
                                    "{name}(): Argument #1 ($connection) must be of type PgSql\\Connection, "
                                )),
                                value_type("connection"),
                                e_str(" given"),
                            ])],
                        ))],
                    ),
                    s_assign("_id", handle("connection")),
                ]),
            ),
            s_assign("_escaped", quote(e_var("_id"), mode, e_var("string"))),
            when(eq(e_var("_escaped"), e_null()), rejected),
            s_return(e_cast(CastType::String, e_var("_escaped"))),
        ])
        .build()
}

/// Reads PostgreSQL's physical column order, type classifications and optional comments.
fn metadata() -> Stmt {
    let query = "SELECT a.attname,a.attnum,t.typname,a.attlen,a.attnotnull,a.atthasdef,a.attndims,t.typtype,coalesce(d.description,'') FROM pg_catalog.pg_class c JOIN pg_catalog.pg_attribute a ON a.attrelid=c.oid JOIN pg_catalog.pg_type t ON a.atttypid=t.oid JOIN pg_catalog.pg_namespace n ON n.oid=c.relnamespace LEFT JOIN pg_catalog.pg_description d ON d.objoid=c.oid AND d.objsubid=a.attnum AND d.classoid='pg_catalog.pg_class'::regclass WHERE a.attnum>0 AND c.relname=$1 AND n.nspname=$2 ORDER BY a.attnum";
    let cell = |i| native("value", vec![e_var("_result_id"), e_var("_row"), e_int(i)]);
    let integer = |i| e_cast(CastType::Int, cell(i));
    let flag = |i, value| eq(cell(i), e_str(value));
    let body = vec![
        s_assign(
            "_names",
            e_call("explode", vec![e_str("."), e_var("table_name"), e_int(2)]),
        ),
        when(
            e_binop(native("sync_ready", vec![handle("connection")]), BinOp::Lt, e_int(0)),
            vec![s_return(e_bool(false))],
        ),
        s_assign("_schema", e_str("public")),
        s_assign("_name", e_index(e_var("_names"), e_int(0))),
        when(
            e_binop(e_call("count", vec![e_var("_names")]), BinOp::Gt, e_int(1)),
            vec![
                s_assign("_schema", e_var("_name")),
                s_assign("_name", e_index(e_var("_names"), e_int(1))),
            ],
        ),
        s_assign(
            "_frame",
            e_call(
                "__elephc_pg_parameter_frame",
                vec![e_array(vec![e_var("_name"), e_var("_schema")])],
            ),
        ),
        s_assign(
            "_id",
            native(
                "exec",
                vec![handle("connection"), e_str(query), e_var("_frame"), e_int(1)],
            ),
        ),
        s_assign("_count", native("rows", vec![e_var("_id")])),
        when(
            e_binop(e_var("_count"), BinOp::LtEq, e_int(0)),
            vec![
                s_expr(native("free", vec![e_var("_id")])),
                s_expr(e_call(
                    "__elephc_builtin_warning",
                    vec![e_concat_all(vec![
                        e_var("operation"),
                        e_str("(): Table '"),
                        e_var("table_name"),
                        e_str("' doesn't exists"),
                    ])],
                )),
                s_return(e_bool(false)),
            ],
        ),
        s_assign("_res", wrap_handle(RESULT)),
        s_assign("_result_id", handle("_res")),
        s_assign("_row", e_int(0)),
        s_assign("_columns", e_array(vec![])),
        s_while(
            e_binop(e_var("_row"), BinOp::Lt, e_var("_count")),
            vec![
                s_assign(
                    "_info",
                    e_array_assoc(vec![
                        (e_str("num"), integer(1)),
                        (e_str("type"), cell(2)),
                        (e_str("len"), integer(3)),
                        (e_str("not null"), flag(4, "t")),
                        (e_str("has default"), flag(5, "t")),
                        (e_str("array dims"), integer(6)),
                        (e_str("is enum"), flag(7, "e")),
                    ]),
                ),
                when(
                    e_var("extended"),
                    vec![
                        s_array_assign("_info", e_str("is base"), flag(7, "b")),
                        s_array_assign("_info", e_str("is composite"), flag(7, "c")),
                        s_array_assign("_info", e_str("is pseudo"), flag(7, "p")),
                        s_array_assign("_info", e_str("description"), cell(8)),
                    ],
                ),
                s_array_assign("_columns", cell(0), e_var("_info")),
                s_assign("_row", e_binop(e_var("_row"), BinOp::Add, e_int(1))),
            ],
        ),
        s_return(e_var("_columns")),
    ];
    function("__elephc_pg_metadata")
        .param("connection", t_class(CONN))
        .param("table_name", TypeExpr::Str)
        .param("extended", TypeExpr::Bool)
        .param("operation", TypeExpr::Str)
        .returns(array_result())
        .body(body)
        .build()
}

/// Registers the relational operations and their private bridge declarations.
pub fn declarations() -> Program {
    use CType::{Int, NullableStr, Str};
    let mut decls = vec![
        external(
            "escape",
            &[("handle", Int), ("mode", Int), ("input", Str)],
            NullableStr,
        ),
        external(
            "convert_value",
            &[
                ("handle", Int),
                ("type", Str),
                ("kind", Str),
                ("input", Str),
                ("flags", Int),
            ],
            NullableStr,
        ),
        escape_wrapper("pg_escape_string", 0),
        escape_wrapper("pg_escape_bytea", 1),
        escape_wrapper("pg_escape_literal", 2),
        escape_wrapper("pg_escape_identifier", 3),
        function("pg_unescape_bytea")
            .param("string", TypeExpr::Str)
            .returns(TypeExpr::Str)
            .returning(e_cast(
                CastType::String,
                e_call("hex2bin", vec![quote(e_int(0), 4, e_var("string"))]),
            ))
            .build(),
        metadata(),
    ];
    let mut meta_body = table_guards("pg_meta_data");
    meta_body.push(s_return(e_call(
        "__elephc_pg_metadata",
        vec![
            e_var("connection"),
            e_var("table_name"),
            e_var("extended"),
            e_str("pg_meta_data"),
        ],
    )));
    decls.push(
        function("pg_meta_data")
            .param("connection", t_class(CONN))
            .param("table_name", TypeExpr::Str)
            .param_default("extended", TypeExpr::Bool, e_bool(false))
            .returns(array_result())
            .body(meta_body)
            .build(),
    );
    decls.extend(dml::declarations());
    decls
}
