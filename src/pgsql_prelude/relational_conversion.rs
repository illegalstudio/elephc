//! Purpose:
//! Builds the catalog-driven PHP value coercion used by pg_convert and DML.
//!
//! Called from:
//! - The relational DML and conversion adapters.
//!
//! Key details:
//! - Columns with database defaults honor the selected conversion flags.

use super::*;

/// Reads the metadata once per associative array, converts each scalar, and
/// omits null defaults unless the caller requested explicit NULL assignments.
pub(super) fn conversion() -> Stmt {
    let field_prefix = || {
        vec![
            e_var("operation"),
            e_str("(): Field \""),
            e_var("_field"),
            e_str("\" "),
        ]
    };
    let field_error = |class_name: &str, end: Vec<Expr>| {
        let mut parts = field_prefix();
        parts.extend(end);
        raise(class_name, parts)
    };
    let mut loop_body = vec![
        string_key(),
        when(
            e_not(e_call(
                "array_key_exists",
                vec![e_var("_field"), e_var("_metadata")],
            )),
            failure(
                e_concat_all(vec![
                    e_var("operation"),
                    e_str("(): Invalid field name ("),
                    e_var("_field"),
                    e_str(") in values"),
                ]),
                "__elephc_builtin_notice",
            ),
        ),
        s_assign("_column", e_index(e_var("_metadata"), e_var("_field"))),
        s_assign("_type", field("_column", "type")),
        s_assign("_kind", e_call("gettype", vec![e_var("_value")])),
        when(
            e_binop(
                e_binop(
                    eq(e_var("_kind"), e_str("array")),
                    BinOp::Or,
                    eq(e_var("_kind"), e_str("object")),
                ),
                BinOp::Or,
                eq(e_var("_kind"), e_str("resource")),
            ),
            vec![raise(
                "TypeError",
                vec![
                    e_str("Values must be of type string|int|float|bool|null, "),
                    value_type("_value"),
                    e_str(" given"),
                ],
            )],
        ),
        s_assign(
            "_encoded",
            native(
                "convert_value",
                vec![
                    e_var("_id"),
                    e_ternary(field("_column", "is enum"), e_str("text"), e_var("_type")),
                    e_var("_kind"),
                    bytes(e_cast(CastType::String, e_var("_value"))),
                    e_var("flags"),
                ],
            ),
        ),
        s_assign(
            "_tag",
            e_call("substr", vec![e_var("_encoded"), e_int(0), e_int(1)]),
        ),
        s_assign("_text", e_call("substr", vec![e_var("_encoded"), e_int(1)])),
        when(
            eq(e_var("_tag"), e_str("t")),
            vec![field_error(
                "TypeError",
                vec![
                    e_str("must be of type "),
                    e_var("_text"),
                    e_str(", "),
                    e_var("_type"),
                    e_str(" given"),
                ],
            )],
        ),
        when(
            eq(e_var("_encoded"), e_str("vbool")),
            vec![field_error(
                "ValueError",
                vec![
                    e_str("must be of type bool, invalid PostgreSQL string boolean value \""),
                    e_var("_value"),
                    e_str("\" given"),
                ],
            )],
        ),
        when(
            eq(e_var("_encoded"), e_str("vinet")),
            vec![field_error(
                "ValueError",
                vec![
                    e_str("must be a valid IPv4 or IPv6 address string, \""),
                    e_var("_value"),
                    e_str("\" given"),
                ],
            )],
        ),
        when(
            eq(e_var("_tag"), e_str("e")),
            failure(
                e_concat_all(vec![
                    e_var("operation"),
                    e_str("(): String value escaping failed for PostgreSQL '"),
                    e_var("_type"),
                    e_str("' ("),
                    e_var("_field"),
                    e_str(")"),
                ]),
                "__elephc_builtin_notice",
            ),
        ),
        when(
            eq(e_var("_encoded"), e_str("sNULL")),
            vec![
                when(
                    e_binop(e_not(flags(2)), BinOp::And, field("_column", "has default")),
                    vec![s_continue(1)],
                ),
                when(
                    e_binop(e_not(flags(8)), BinOp::And, field("_column", "not null")),
                    vec![
                        s_expr(e_call(
                            "__elephc_builtin_notice",
                            vec![e_concat_all(vec![
                                e_var("operation"),
                                e_str("(): Detected NULL for 'NOT NULL' field '"),
                                e_var("_field"),
                                e_str("'"),
                            ])],
                        )),
                        s_assign(
                            "_expected",
                            native(
                                "convert_value",
                                vec![
                                    e_var("_id"),
                                    e_var("_type"),
                                    e_str("invalid"),
                                    e_str(""),
                                    e_var("flags"),
                                ],
                            ),
                        ),
                        field_error(
                            "TypeError",
                            vec![
                                e_str("must be of type "),
                                e_call("substr", vec![e_var("_expected"), e_int(1)]),
                                e_str(", "),
                                e_var("_type"),
                                e_str(" given"),
                            ],
                        ),
                    ],
                ),
            ],
        ),
        s_assign("_key", quote(e_var("_id"), 5, e_var("_field"))),
        when(eq(e_var("_key"), e_null()), vec![s_return(e_bool(false))]),
    ];
    loop_body.push(s_if(
        eq(e_var("_tag"), e_str("i")),
        vec![s_array_assign(
            "_out",
            e_var("_key"),
            e_cast(CastType::Int, e_var("_value")),
        )],
        vec![(
            eq(e_var("_tag"), e_str("f")),
            vec![s_array_assign(
                "_out",
                e_var("_key"),
                e_cast(CastType::Float, e_var("_value")),
            )],
        )],
        Some(vec![s_array_assign("_out", e_var("_key"), e_var("_text"))]),
    ));
    function("__elephc_pg_convert_values")
        .param("connection", t_class(CONN))
        .param("table_name", TypeExpr::Str)
        .param("values", t_array())
        .param("flags", TypeExpr::Int)
        .param("operation", TypeExpr::Str)
        .returns(array_result())
        .body(vec![
            s_assign("_id", handle("connection")),
            s_assign(
                "_metadata",
                e_call(
                    "__elephc_pg_metadata",
                    vec![
                        e_var("connection"),
                        e_var("table_name"),
                        e_bool(false),
                        e_var("operation"),
                    ],
                ),
            ),
            when(
                eq(e_var("_metadata"), e_bool(false)),
                vec![s_return(e_bool(false))],
            ),
            s_assign("_out", e_array(vec![])),
            s_foreach(e_var("values"), Some("_field"), "_value", loop_body),
            s_return(e_var("_out")),
        ])
        .build()
}
