//! Purpose:
//! Builds PHP connection and result wrappers and their typed libpq calls.
//!
//! Called from:
//! - The pgsql prelude injector.
//!
//! Key details:
//! - PHP owns object identity and the current result cursor. Native handles own libpq storage.

use elephc_chopper::syntax::parser::ast::{BinOp, CType, CastType, Expr, Program, Stmt, StmtKind, TypeExpr};
use elephc_core::php_version::PhpVersion;
use crate::synthetic_class::*;

pub const CONN: &str = "PgSql\\Connection";
pub const RESULT: &str = "PgSql\\Result";

/// Parses a compiler-owned PHP fragment with distinct internal node identities.
/// Adapters start at line one and must never share the caller's source positions.
pub fn parse_adapter(source: &str) -> Program {
    let mut tokens = elephc_chopper::syntax::lexer::tokenize(source).expect("valid pgsql adapter tokens");
    for (_, metadata) in &mut tokens {
        metadata.span = elephc_chopper::syntax::span::Span::synthetic();
    }
    elephc_chopper::syntax::parser::parse_internal(&tokens).expect("valid pgsql adapter declarations")
}

/// Builds a call to the corresponding private bridge operation.
pub fn native(name: &str, args: Vec<Expr>) -> Expr {
    e_call(&format!("\\elephc_pg_{name}"), args)
}

/// Gets the checked handle of a PHP wrapper.
pub fn handle(object: &str) -> Expr {
    e_method_call(e_var(object), "__elephc_handle", vec![])
}

/// Declares a bridge entry with an ABI shared by every target.
pub fn external(name: &str, params: &[(&str, CType)], result: CType) -> Stmt {
    let mut decl = extern_fn(&format!("elephc_pg_{name}"), "elephc_pgsql");
    for (param, ty) in params {
        decl = decl.param(param, ty.clone());
    }
    decl.returns(result).build()
}

/// Builds a guard with one failure path.
pub fn when(condition: Expr, body: Vec<Stmt>) -> Stmt {
    s_if(condition, body, vec![], None)
}

/// Raises the PHP exception attached to a rejected operation.
pub fn error(class_name: &str, message: &str) -> Stmt {
    s_throw(e_new_fq(class_name, vec![e_str(message)]))
}

/// Builds the opaque PHP object and gives it sole ownership of its bridge entry.
pub fn owner(name: &str, release: &str, result: bool) -> Stmt {
    let object_kind = match name {
        "Connection" => "connection",
        "Result" => "result",
        _ => "large object",
    };
    let factory = match name {
        "Connection" => "pg_connect() or pg_pconnect()",
        "Result" => "a dedicated function",
        _ => "pg_lo_open()",
    };
    let close = native(release, vec![e_this_prop("handle")]);
    let mut owner = class(name)
        .final_()
        .private_prop("handle", TypeExpr::Int, Some(e_int(0)))
        .private_static_prop("__elephc_pending_handle", TypeExpr::Int, Some(e_int(0)))
        .method(
            method("__construct").body(vec![
                when(e_not(e_self_static_prop("__elephc_pending_handle")), vec![error(
                    "Error", &format!("Cannot directly construct PgSql\\{name}, use {factory} instead"),
                )]),
                s_prop_assign(e_this(), "handle", e_self_static_prop("__elephc_pending_handle")),
                s_self_static_prop_assign("__elephc_pending_handle", e_int(0)),
            ]),
        )
        .method(
            method("__elephc_from_handle")
                .static_()
                .param("handle", TypeExpr::Int)
                .returns(t_class(&format!("\\PgSql\\{name}")))
                .body(vec![
                    s_self_static_prop_assign("__elephc_pending_handle", e_var("handle")),
                    s_return(e_new_self(vec![])),
                ]),
        )
        .method(method("__elephc_handle").returns(TypeExpr::Int).body(vec![
            when(
                e_not(e_this_prop("handle")),
                vec![error(
                    "Error",
                    &format!("PostgreSQL {object_kind} has already been closed"),
                )],
            ),
            s_return(e_this_prop("handle")),
        ]))
        .method(method("__elephc_release").body(vec![
            s_expr(close.clone()),
            s_prop_assign(e_this(), "handle", e_int(0)),
        ]))
        .method(method("__destruct").body(vec![s_expr(close)]))
        .method(
            method("__debugInfo")
                .returns(t_array())
                .returning(e_array(vec![])),
        )
        .method(method("__clone").private().body(vec![]))
        .method(method("__serialize").returns(t_array()).body(vec![error(
            "Exception",
            &format!("Serialization of 'PgSql\\{name}' is not allowed"),
        )]))
        .method(
            method("__unserialize")
                .param("data", t_array())
                .returns(TypeExpr::Void)
                .body(vec![error(
                    "Exception",
                    &format!("Unserialization of 'PgSql\\{name}' is not allowed"),
                )]),
        );
    if name == "Connection" {
        owner = owner.method(
            method("__elephc_is_open")
                .returns(TypeExpr::Bool)
                .returning(e_binop(e_this_prop("handle"), BinOp::NotEq, e_int(0))),
        );
    }
    if result {
        owner = owner.prop("__elephc_row", TypeExpr::Int, Some(e_int(0)));
    }
    owner.build()
}

/// Emits a PHP object or false after a native operation.
pub fn wrap_handle(class_name: &str) -> Expr {
    e_static_call(class_name, "__elephc_from_handle", vec![e_var("_id")])
}

/// Opens or reuses the connection for a conninfo string, then updates the default link.
fn connect(persistent: bool) -> Stmt {
    let name = if persistent {
        "pg_pconnect"
    } else {
        "pg_connect"
    };
    function(name).param("connection_string", TypeExpr::Str)
        .param_default("flags", TypeExpr::Int, e_int(0))
        .returns(TypeExpr::Union(vec![t_class(CONN), TypeExpr::False])).body(vec![
            s_global("__elephc_pg_default"), s_global("__elephc_pg_connections"),
            s_assign("_persistent", e_binop(e_bool(persistent), BinOp::And, native("ini_integer", vec![e_int(0)]))),
            when(e_binop(e_call("strpos", vec![e_var("connection_string"), e_str("\0")]), BinOp::StrictNotEq, e_bool(false)),
                vec![error("ValueError", &format!("{name}(): Argument #1 ($connection_string) must not contain any null bytes"))]),
            s_assign("_cachekey", e_concat_all(vec![e_var("connection_string"), e_str("\0"), e_binop(e_var("flags"), BinOp::BitAnd, e_int(!2))])),
            s_assign("__elephc_pg_connections", e_null_coalesce(e_var("__elephc_pg_connections"), e_array(vec![]))),
            s_assign("_ref", e_null_coalesce(e_index(e_var("__elephc_pg_connections"), e_var("_cachekey")), e_null())),
            when(e_binop(
                e_binop(e_not(e_var("_persistent")), BinOp::And, e_not(e_binop(e_var("flags"), BinOp::BitAnd, e_int(2)))),
                BinOp::And, e_call("is_array", vec![e_var("_ref")])
            ), vec![
                s_assign("_owner_id", e_cast(CastType::Int, e_index(e_var("_ref"), e_int(0)))),
                s_assign("_cached", e_var("__elephc_pg_default")),
                when(e_binop(e_not(e_instance_of(e_var("_cached"), CONN)), BinOp::Or,
                    e_binop(e_call("spl_object_id",vec![e_var("_cached")]), BinOp::StrictNotEq, e_var("_owner_id"))),
                    vec![s_assign("_cached", e_call("__elephc_pg_weak_connection", vec![e_var("_owner_id")]))]),
                when(e_instance_of(e_var("_cached"), CONN), vec![
                    when(e_binop(e_method_call(e_var("_cached"), "__elephc_is_open",vec![]), BinOp::And,
                        e_binop(handle("_cached"), BinOp::StrictEq, e_index(e_var("_ref"),e_int(1)))),
                        vec![s_assign("__elephc_pg_default", e_var("_cached")),s_return(e_var("_cached"))]),
                ]),
            ]),
            s_assign("_id", native("connect", vec![e_var("connection_string"), e_var("flags"), e_cast(CastType::Int, e_var("_persistent")), native("ini_integer", vec![e_int(1)]), native("ini_integer", vec![e_int(2)])])),
            when(e_not(e_var("_id")), vec![s_expr(e_call("__elephc_builtin_warning", vec![
                e_concat(e_str(&format!("{name}(): ")), native("error", vec![e_int(0)]))
            ])), s_return(e_bool(false))]),
            s_assign("_conn", wrap_handle(CONN)), s_assign("__elephc_pg_default", e_var("_conn")),
            when(e_not(e_var("_persistent")), vec![s_array_assign("__elephc_pg_connections", e_var("_cachekey"), e_array(vec![e_call("spl_object_id", vec![e_var("_conn")]), e_var("_id")]))]),
            s_return(e_var("_conn")),
        ]).build()
}

/// Resolves the implicit default connection once per call.
fn connection() -> Stmt {
    function("__elephc_pg_link")
        .param("connection", t_mixed())
        .param_default("caller", TypeExpr::Str, e_str(""))
        .returns(t_class(CONN))
        .body(vec![
            when(
                e_instance_of(e_var("connection"), CONN),
                vec![s_return(e_var("connection"))],
            ),
            when(
                e_binop(
                    e_binop(e_const("PHP_VERSION_ID"), BinOp::GtEq, e_int(80100)),
                    BinOp::And,
                    e_binop(e_var("caller"), BinOp::StrictNotEq, e_str("")),
                ),
                vec![s_expr(e_call(
                    "__elephc_builtin_deprecated",
                    vec![e_concat(
                        e_var("caller"),
                        e_str("(): Automatic fetching of PostgreSQL connection is deprecated"),
                    )],
                ))],
            ),
            s_global("__elephc_pg_default"),
            when(
                e_instance_of(e_var("__elephc_pg_default"), CONN),
                vec![s_return(e_var("__elephc_pg_default"))],
            ),
            error("Error", "No PostgreSQL connection opened yet"),
        ])
        .build()
}

/// Preserves the PHP notice and its position relative to the following query.
pub fn sync_ready(name: &str) -> Vec<Stmt> {
    let notice = |message: &str| {
        s_expr(e_call(
            "__elephc_builtin_notice",
            vec![e_str(&format!("{name}(): {message}"))],
        ))
    };
    vec![
        s_assign("_pending", native("sync_ready", vec![handle("_conn")])),
        when(
            e_binop(e_var("_pending"), BinOp::StrictEq, e_int(-2)),
            vec![notice("Finish the active COPY operation before issuing another command"), s_return(e_bool(false))],
        ),
        when(
            e_binop(e_var("_pending"), BinOp::Lt, e_int(0)),
            vec![
                notice("Cannot set connection to blocking mode"),
                s_return(e_bool(false)),
            ],
        ),
        when(
            e_var("_pending"),
            vec![notice(
                "Found results on this connection. Use pg_get_result() to get these results first",
            )],
        ),
    ]
}

/// Implements the simple and parameterized libpq query protocols.
fn query(name: &str, params: bool) -> Stmt {
    let mut decl = function(name).param_untyped("connection");
    decl = if params {
        decl.param_untyped("query")
            .param_default("params", t_array(), e_array(vec![]))
    } else {
        decl.param_default("query", TypeExpr::Str, e_str(""))
    };
    let mut implicit = vec![
        s_assign("_sql", e_cast(CastType::String, e_var("connection"))),
        s_assign(
            "_conn",
            e_call("__elephc_pg_link", vec![e_null(), e_str(name)]),
        ),
    ];
    if params {
        implicit.push(s_assign("params", e_cast(CastType::Array, e_var("query"))));
    }
    let mut body = vec![
        s_if(
            e_instance_of(e_var("connection"), CONN),
            vec![
                s_assign(
                    "_conn",
                    e_call("__elephc_pg_link", vec![e_var("connection")]),
                ),
                s_assign("_sql", e_cast(CastType::String, e_var("query"))),
            ],
            vec![],
            Some(implicit),
        ),
        s_assign("_frame", e_str("")),
    ];
    body.extend(sync_ready(name));
    if params {
        body.push(s_assign(
            "_frame",
            e_call("__elephc_pg_parameter_frame", vec![e_var("params")]),
        ));
    }
    body.extend([
        s_assign(
            "_id",
            native(
                "exec",
                vec![
                    handle("_conn"),
                    e_var("_sql"),
                    e_var("_frame"),
                    e_int(i64::from(params)),
                ],
            ),
        ),
        when(
            e_not(e_var("_id")),
            vec![
                s_expr(e_call(
                    "__elephc_builtin_warning",
                    vec![e_concat(
                        e_str(&format!("{name}(): Query failed: ")),
                        e_call("rtrim", vec![native("error", vec![handle("_conn")])]),
                    )],
                )),
                s_return(e_bool(false)),
            ],
        ),
        s_return(wrap_handle(RESULT)),
    ]);
    decl.returns(TypeExpr::Union(vec![t_class(RESULT), TypeExpr::False]))
        .body(body)
        .build()
}

/// Encodes SQL parameters for both simple parameterized and prepared execution.
fn parameter_frame() -> Stmt {
    let mut body = vec![s_assign("_frame", e_str(""))];
    body.push(s_foreach(
        e_var("params"),
        None,
        "_value",
        vec![s_if(
            e_binop(e_var("_value"), BinOp::StrictEq, e_null()),
            vec![s_assign("_frame", e_concat(e_var("_frame"), e_str("-1:")))],
            vec![],
            Some(vec![
                s_assign(
                    "_text",
                    e_index(
                        e_call(
                            "explode",
                            vec![
                                e_str("\0"),
                                e_cast(CastType::String, e_var("_value")),
                                e_int(2),
                            ],
                        ),
                        e_int(0),
                    ),
                ),
                s_assign(
                    "_frame",
                    e_concat_all(vec![
                        e_var("_frame"),
                        e_call("strlen", vec![e_var("_text")]),
                        e_str(":"),
                        e_var("_text"),
                    ]),
                ),
            ]),
        )],
    ));
    body.push(s_return(e_var("_frame")));
    function("__elephc_pg_parameter_frame")
        .param("params", t_array())
        .returns(TypeExpr::Str)
        .body(body)
        .build()
}

/// Keeps the public spelling in diagnostics, including deprecated aliases.
pub fn public_function_name() -> Expr {
    Expr::new(
        elephc_chopper::syntax::parser::ast::ExprKind::MagicConstant(elephc_chopper::syntax::parser::ast::MagicConstant::Function),
        elephc_chopper::syntax::span::Span::synthetic(),
    )
}

/// Explicit row numbers warn on overflow. An exhausted implicit cursor only returns false.
pub fn row_out_of_bounds(explicit: Expr) -> Vec<Stmt> {
    vec![
        when(explicit, vec![s_expr(e_call(
            "__elephc_pg_jump_warning", vec![e_var("result"), e_var("_row"), public_function_name()],
        ))]),
        s_return(e_bool(false)),
    ]
}

/// Fetches one row in the requested key layout and advances the result cursor.
fn fetch(name: &str, default_mode: i64, accepts_mode: bool) -> Stmt {
    let mut decl = function(name)
        .param("result", t_class(RESULT))
        .param_default("row", t_nullable(TypeExpr::Int), e_null());
    if accepts_mode {
        decl = decl.param_default("mode", TypeExpr::Int, e_int(default_mode));
    }
    let mode = if accepts_mode {
        e_var("mode")
    } else {
        e_int(default_mode)
    };
    let mut body = vec![
        s_assign(
            "_row",
            e_null_coalesce(e_var("row"), e_prop(e_var("result"), "__elephc_row")),
        ),
        when(
            e_binop(e_var("_row"), BinOp::Lt, e_int(0)),
            vec![error(
                "ValueError",
                &format!("{name}(): Argument #2 ($row) must be greater than or equal to 0"),
            )],
        ),
        s_assign("_id", handle("result")),
        when(
            e_binop(
                e_var("_row"),
                BinOp::GtEq,
                native("rows", vec![e_var("_id")]),
            ),
            row_out_of_bounds(e_binop(e_var("row"), BinOp::StrictNotEq, e_null())),
        ),
        s_prop_assign(
            e_var("result"),
            "__elephc_row",
            e_ternary(
                e_binop(e_var("row"), BinOp::StrictEq, e_null()),
                e_binop(e_var("_row"), BinOp::Add, e_int(1)),
                e_var("_row"),
            ),
        ),
        s_assign("_out", e_array(vec![])),
        s_assign("_fields", native("fields", vec![e_var("_id")])),
        s_assign("_i", e_int(0)),
    ];
    if accepts_mode {
        body.insert(2, when(e_not(e_binop(mode.clone(), BinOp::BitAnd, e_int(3))), vec![error("ValueError", &format!("{name}(): Argument #3 ($mode) must be one of PGSQL_ASSOC, PGSQL_NUM, or PGSQL_BOTH"))]));
    }
    body.push(s_while(
        e_binop(e_var("_i"), BinOp::Lt, e_var("_fields")),
        vec![
            s_assign(
                "_cell",
                native("value", vec![e_var("_id"), e_var("_row"), e_var("_i")]),
            ),
            when(
                e_binop(mode.clone(), BinOp::BitAnd, e_int(2)),
                vec![s_array_assign("_out", e_var("_i"), e_var("_cell"))],
            ),
            when(
                e_binop(mode, BinOp::BitAnd, e_int(1)),
                vec![s_array_assign(
                    "_out",
                    native("field_name", vec![e_var("_id"), e_var("_i")]),
                    e_var("_cell"),
                )],
            ),
            s_assign("_i", e_binop(e_var("_i"), BinOp::Add, e_int(1))),
        ],
    ));
    body.push(s_return(e_var("_out")));
    decl.returns(TypeExpr::Union(vec![t_array(), TypeExpr::False]))
        .body(body)
        .build()
}

/// Builds declarations in dependency order.
pub fn declarations(version: PhpVersion) -> Program {
    use CType::{Int, NullableStr, Str};
    let mut decls = vec![
        external(
            "connect",
            &[
                ("info", Str),
                ("flags", Int),
                ("persistent", Int),
                ("max_links", Int),
                ("max_persistent", Int),
            ],
            Int,
        ),
        external("sync_ready", &[("handle", Int)], Int),
        external("error", &[("handle", Int)], Str),
        external("connect_poll", &[("handle", Int)], Int),
        external("close", &[("handle", Int)], Int),
        external(
            "exec",
            &[
                ("handle", Int),
                ("query", Str),
                ("frame", Str),
                ("parameterized", Int),
            ],
            Int,
        ),
        external("free", &[("handle", Int)], Int),
        external("rows", &[("handle", Int)], Int),
        external("fields", &[("handle", Int)], Int),
        external(
            "value",
            &[("handle", Int), ("row", Int), ("column", Int)],
            NullableStr,
        ),
        external("field_name", &[("handle", Int), ("column", Int)], Str),
        s_namespace(
            "PgSql",
            vec![
                owner("Connection", "close", false),
                owner("Result", "free", true),
            ],
        ),
        parameter_frame(),
        connection(),
        connect(false),
        connect(true),
        query("pg_query", false),
        query("pg_exec", false),
        query("pg_query_params", true),
        fetch("pg_fetch_assoc", 1, false),
        fetch("pg_fetch_row", 2, true),
        fetch("pg_fetch_array", 3, true),
    ];
    for constant in elephc_builtin_contract::constants().iter().filter(|c| {
        c.module == elephc_builtin_contract::PhpModule::Pgsql
            && c.since.is_none_or(|min| min <= version)
    }) {
        use elephc_builtin_contract::ConstValue;
        let value = match elephc_builtin_contract::pgsql_constant_value(constant, version) {
            ConstValue::Int(value) => e_int(value),
            ConstValue::Str(value) => e_str(value),
            _ => unreachable!("unexpected PostgreSQL constant type"),
        };
        decls.push(s_const(constant.name, value));
    }
    for (name, operation, arg, class_name) in [
        ("pg_num_rows", "rows", "result", RESULT),
        ("pg_num_fields", "fields", "result", RESULT),
        ("pg_connect_poll", "connect_poll", "connection", CONN),
    ] {
        decls.push(
            function(name)
                .param(arg, t_class(class_name))
                .returns(TypeExpr::Int)
                .returning(native(operation, vec![handle(arg)]))
                .build(),
        );
    }
    decls.push(
        function("pg_free_result")
            .param("result", t_class(RESULT))
            .returns(TypeExpr::Bool)
            .body(vec![
                s_expr(handle("result")),
                s_expr(e_method_call(e_var("result"), "__elephc_release", vec![])),
                s_return(e_bool(true)),
            ])
            .build(),
    );
    decls.push(
        function("pg_close")
            .param_default("connection", t_nullable(t_class(CONN)), e_null())
            .returns(TypeExpr::Bool)
            .body(vec![
                s_global("__elephc_pg_default"),
                s_global("__elephc_pg_connections"),
                s_assign(
                    "_conn",
                    e_call(
                        "__elephc_pg_link",
                        vec![e_var("connection"), e_str("pg_close")],
                    ),
                ),
                s_expr(handle("_conn")),
                when(
                    e_binop(e_var("connection"), BinOp::StrictEq, e_null()),
                    vec![
                        s_assign("__elephc_pg_default", e_null()),
                        s_return(e_bool(true)),
                    ],
                ),
                when(
                    e_binop(
                        e_var("_conn"),
                        BinOp::StrictEq,
                        e_var("__elephc_pg_default"),
                    ),
                    vec![s_assign("__elephc_pg_default", e_null())],
                ),
                s_expr(e_method_call(e_var("_conn"), "__elephc_release", vec![])),
                s_return(e_bool(true)),
            ])
            .build(),
    );
    decls.extend(super::metadata::declarations());
    decls.extend(super::advanced::declarations());
    decls.extend(super::relational::declarations());
    decls.extend(parse_adapter(include_str!("fetch_object.php")));
    add_aliases(&mut decls);
    decls.retain(|stmt| match &stmt.kind {
        StmtKind::FunctionDecl { name, .. } => elephc_builtin_contract::lookup(name)
            .and_then(|contract| contract.since)
            .is_none_or(|since| since <= version),
        _ => true,
    });
    decls
}

/// Gives legacy spellings the canonical signature and PHP deprecation diagnostic.
fn add_aliases(declarations: &mut Program) {
    for contract in elephc_builtin_contract::contracts()
        .iter()
        .filter(|c| c.module == elephc_builtin_contract::PhpModule::Pgsql)
    {
        let Some(deprecation) = contract.deprecation else {
            continue;
        };
        let Some(canonical) = deprecation
            .message
            .strip_prefix("use ")
            .and_then(|m| m.strip_suffix("() instead"))
        else {
            continue;
        };
        let has_name = |stmt: &Stmt, wanted: &str| matches!(&stmt.kind, StmtKind::FunctionDecl {name, ..} if name == wanted);
        if declarations.iter().any(|s| has_name(s, contract.name)) {
            continue;
        }
        let mut alias = declarations
            .iter()
            .find(|s| has_name(s, canonical))
            .expect("pgsql alias target")
            .clone();
        if let StmtKind::FunctionDecl { name, body, .. } = &mut alias.kind {
            *name = contract.name.into();
            if matches!(contract.name, "pg_fieldprtlen" | "pg_fieldisnull" | "pg_result") {
                let null_row = e_binop(e_var("row"), BinOp::StrictEq, e_null());
                body.insert(0, when(
                    e_binop(e_binop(e_call("func_num_args", vec![]), BinOp::StrictEq, e_int(3)), BinOp::And, null_row),
                    vec![
                        when(e_binop(e_const("PHP_VERSION_ID"), BinOp::GtEq, e_int(80100)), vec![
                            s_expr(e_call("__elephc_builtin_deprecated", vec![e_str(&format!("{}(): Passing null to parameter #2 ($row) of type int is deprecated", contract.name))])),
                        ]),
                        s_assign("row", e_int(0)),
                    ],
                ));
            }
            body.insert(
                0,
                s_expr(e_call(
                    "__elephc_builtin_deprecated",
                    vec![e_str(&format!(
                        "Function {}() is deprecated since 8.0, {}",
                        contract.name, deprecation.message
                    ))],
                )),
            );
        }
        declarations.push(alias);
    }
}
