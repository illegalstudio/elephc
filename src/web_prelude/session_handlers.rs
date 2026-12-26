//! Purpose:
//! Builds the PHP functions that register a user session handler and the ones that call it.
//!
//! Called from:
//! - `crate::web_prelude::build`, which lists these declarations in the web prelude.
//!
//! Key details:
//! - Every call to a user handler goes through one `__elephc_session_user_*` function. It
//!   refuses a call made from inside another one, as php-src's `ps_call_handler()` does.
//! - `$at` is the prefix php-src puts before a warning, such as `session_destroy(): `.
//! - A handler that throws while storage is opened, read, written or destroyed leaves the session
//!   closed, so the end of the request does not call it again.
//! - A program that cannot reach `session_set_save_handler()` gets [`without_handlers`] instead:
//!   the same call steps, which refuse at once. Calling an unknown method by name would keep
//!   every function of the program reachable.

use crate::parser::ast::{BinOp, CastType, Expr, Stmt, StmtKind, TypeExpr};
use crate::synthetic_class::{
    e_neg,
    class, e_array, e_binop, e_bool, e_call, e_cast, e_const, e_index, e_instance_of, e_int,
    e_method_call, e_new, e_not, e_null, e_prop, e_static_prop, e_str, e_ternary, e_this, e_this_prop,
    e_var, function, method, s_assign, s_expr, s_if, s_prop_assign, s_return, s_return_void,
    s_static_prop_array_assign, s_static_prop_assign, s_throw, s_try, t_class, t_mixed, t_nullable,
    t_union,
};
use crate::web_prelude::session_settings::{both, bridge, concat, is, raise, setting_guards, since, when};

/// The class that holds the prelude's session state.
const STATE: &str = "__ElephcSessionState";

/// The class that wraps individual callbacks in the handler interfaces.
const CALLABLE_HANDLER: &str = "__ElephcCallableSessionHandler";

/// The callbacks in call order: the parameter PHP names, and the property that keeps it.
const CALLBACKS: &[(&str, &str)] = &[
    ("open", "openCb"),
    ("close", "closeCb"),
    ("read", "readCb"),
    ("write", "writeCb"),
    ("destroy", "destroyCb"),
    ("gc", "gcCb"),
    ("create_sid", "createSidCb"),
    ("validate_sid", "validateIdCb"),
    ("update_timestamp", "updateTimestampCb"),
];

/// How many callbacks are mandatory.
const MANDATORY: usize = 6;

/// `left || right`.
fn either(left: Expr, right: Expr) -> Expr {
    e_binop(left, BinOp::Or, right)
}

/// `string|false`.
fn string_or_false() -> TypeExpr {
    t_union(vec![TypeExpr::Str, TypeExpr::False])
}

/// Calls the user handler registered for this request with `args`, for the storage step `name`.
pub(super) fn call_user(name: &str, at: Expr, args: Vec<Expr>) -> Expr {
    e_call(&format!("__elephc_session_user_{name}"), std::iter::once(at).chain(args).collect())
}

/// Whether the registered handler offers the optional method `name`.
pub(super) fn user_has(name: &str) -> Expr {
    e_call("__elephc_session_user_has", vec![e_str(name)])
}

/// `__elephc_session_enter($at)` — starts a call to the user handler, unless one is running.
fn decl_fn_enter() -> Stmt {
    function("__elephc_session_enter")
        .param("at", TypeExpr::Str)
        .returns(TypeExpr::Bool)
        .body(vec![
            s_static_prop_assign(STATE, "handlerAt", e_var("at")),
            when(
                e_static_prop(STATE, "inHandler"),
                vec![
                    s_static_prop_assign(STATE, "inHandler", e_bool(false)),
                    raise(
                        concat(vec![e_var("at"), e_str("Cannot call session save handler in a recursive manner")]),
                        "E_WARNING",
                    ),
                    s_return(e_bool(false)),
                ],
            ),
            s_static_prop_assign(STATE, "inHandler", e_bool(true)),
            s_return(e_bool(true)),
        ])
        .build()
}

/// One storage step: `__elephc_session_user_<name>($at, …)` answers `refused` when no handler may
/// run, and otherwise the value of `call`, which reads the handler in `$h`.
///
/// `closes` marks a step whose exception ends the session.
fn step(name: &str, params: &[(&str, TypeExpr)], returns: TypeExpr, refused: Expr, closes: bool, call: Expr) -> Stmt {
    let leave = || s_static_prop_assign(STATE, "inHandler", e_bool(false));
    let mut on_throw = vec![leave()];
    if closes {
        on_throw.push(s_expr(bridge("set_status", vec![e_const("PHP_SESSION_NONE")])));
    }
    on_throw.push(s_throw(e_var("thrown")));
    let mut declaration = function(&format!("__elephc_session_user_{name}")).param("at", TypeExpr::Str);
    for (param, ty) in params {
        declaration = declaration.param(param, ty.clone());
    }
    declaration
        .returns(returns)
        .body(vec![
            s_assign("h", e_static_prop(STATE, "handler")),
            when(is("h", e_null()), vec![s_return(refused.clone())]),
            when(
                e_not(e_call("__elephc_session_enter", vec![e_var("at")])),
                vec![s_return(refused)],
            ),
            s_try(
                vec![s_assign("answer", call)],
                vec![(vec!["Throwable"], Some("thrown"), on_throw)],
                None,
            ),
            leave(),
            s_return(e_var("answer")),
        ])
        .build()
}

/// Calls an optional method of the handler: directly when it implements `interface`, by name when
/// it only declares the method, as php-src still accepts, and `otherwise` when it has neither.
fn optional_method(interface: &str, name: &str, args: Vec<Expr>, cast: CastType, otherwise: Expr) -> Expr {
    let mut by_name = vec![e_array(vec![e_var("h"), e_str(name)])];
    by_name.extend(args.iter().cloned());
    e_ternary(
        e_instance_of(e_var("h"), interface),
        e_method_call(e_var("h"), name, args),
        e_ternary(
            declares(name),
            e_cast(cast, e_call("call_user_func", by_name)),
            otherwise,
        ),
    )
}

/// Whether the class of `$h` declares the method `name`, which the lookup needs as a literal.
fn declares(name: &str) -> Expr {
    e_call("method_exists", vec![e_call("get_class", vec![e_var("h")]), e_str(name)])
}

/// The functions of this module that only a registered handler needs.
pub(super) fn is_handler_decl(name: &str) -> bool {
    name == CALLABLE_HANDLER
        || name.starts_with("__elephc_session_user_")
        || ["session_set_save_handler", "__elephc_session_check_callback", "__elephc_session_enter"].contains(&name)
}

/// Everything [`is_handler_decl`] names.
pub(super) fn with_handlers() -> Vec<Stmt> {
    let mut declarations = steps();
    declarations.extend([
        decl_fn_enter(),
        decl_fn_user_has(),
        decl_class_callable_handler(),
        decl_fn_check_callback(),
        decl_fn_session_set_save_handler(),
    ]);
    declarations
}

/// The call steps of a program that cannot register a handler: each one only refuses.
pub(super) fn without_handlers() -> Vec<Stmt> {
    crate::synthetic_class::internal_declarations(|| {
        steps()
            .into_iter()
            .chain([decl_fn_user_has()])
            .map(|mut declaration| {
                if let StmtKind::FunctionDecl { body, .. } = &mut declaration.kind {
                    let refusal = body.iter().find_map(|stmt| match &stmt.kind {
                        StmtKind::If { then_body, .. } => Some(then_body.clone()),
                        _ => None,
                    });
                    *body = refusal.expect("a call step starts by refusing without a handler");
                }
                declaration
            })
            .collect()
    })
}

/// The functions that call each storage step of the user handler.
fn steps() -> Vec<Stmt> {
    let id = || ("id", TypeExpr::Str);
    let data = || ("data", TypeExpr::Str);
    let handler = |name: &str, args: Vec<Expr>| e_method_call(e_var("h"), name, args);
    let timestamps = "SessionUpdateTimestampHandlerInterface";
    let ids = "SessionIdInterface";
    vec![
        step("open", &[("path", TypeExpr::Str), ("name", TypeExpr::Str)], TypeExpr::Bool, e_bool(false), true,
            handler("open", vec![e_var("path"), e_var("name")])),
        step("close", &[], TypeExpr::Bool, e_bool(false), true, handler("close", vec![])),
        step("read", &[id()], string_or_false(), e_bool(false), true, handler("read", vec![e_var("id")])),
        step("write", &[id(), data()], TypeExpr::Bool, e_bool(false), true,
            handler("write", vec![e_var("id"), e_var("data")])),
        step("update", &[id(), data()], TypeExpr::Bool, e_bool(false), true,
            optional_method(timestamps, "updateTimestamp", vec![e_var("id"), e_var("data")], CastType::Bool, e_bool(false))),
        step("destroy", &[id()], TypeExpr::Bool, e_bool(false), true, handler("destroy", vec![e_var("id")])),
        step("gc", &[("lifetime", TypeExpr::Int)], t_union(vec![TypeExpr::Int, TypeExpr::False]), e_bool(false), false,
            handler("gc", vec![e_var("lifetime")])),
        step("create_sid", &[], TypeExpr::Str, e_str(""), false,
            optional_method(ids, "create_sid", vec![], CastType::String, bridge("create_id", vec![e_str("")]))),
        step("validate", &[id()], TypeExpr::Bool, e_bool(false), false,
            optional_method(timestamps, "validateId", vec![e_var("id")], CastType::Bool, e_bool(true))),
    ]
}

/// `__elephc_session_user_has($method)` — whether the handler declares an optional method, under
/// the name the interface gives it.
fn decl_fn_user_has() -> Stmt {
    function("__elephc_session_user_has")
        .param("method", TypeExpr::Str)
        .returns(TypeExpr::Bool)
        .body(vec![
            s_assign("h", e_static_prop(STATE, "handler")),
            when(is("h", e_null()), vec![s_return(e_bool(false))]),
            when(
                e_instance_of(e_var("h"), CALLABLE_HANDLER),
                vec![s_return(e_method_call(e_var("h"), "has", vec![e_var("method")]))],
            ),
            when(is("method", e_str("create_sid")), vec![s_return(declares("create_sid"))]),
            when(is("method", e_str("validateId")), vec![s_return(declares("validateId"))]),
            s_return(declares("updateTimestamp")),
        ])
        .build()
}

/// `$this-><prop>` called with `args`.
fn callback(prop: &str, args: Vec<Expr>) -> Expr {
    e_call("call_user_func", std::iter::once(e_this_prop(prop)).chain(args).collect())
}

/// `return $this->bool(callback(…))`.
fn return_checked(prop: &str, args: Vec<Expr>) -> Stmt {
    s_return(e_method_call(e_this(), "bool", vec![callback(prop, args)]))
}

/// `$this-><prop> !== null`.
fn given(prop: &str) -> Expr {
    e_binop(e_this_prop(prop), BinOp::StrictNotEq, e_null())
}

/// The handler that individual callbacks become.
fn decl_class_callable_handler() -> Stmt {
    let mut declaration = class(CALLABLE_HANDLER)
        .implements("SessionHandlerInterface")
        .implements("SessionIdInterface")
        .implements("SessionUpdateTimestampHandlerInterface");
    let mut constructor = method("__construct");
    let mut store = Vec::new();
    for (param, prop) in CALLBACKS {
        declaration = declaration.prop(prop, t_mixed(), None);
        constructor = constructor.param(param, t_mixed());
        store.push(s_prop_assign(e_this(), prop, e_var(param)));
    }
    let returned = concat(vec![
        e_str("Session callback must have a return value of type bool, "),
        e_call("get_debug_type", vec![e_var("answer")]),
        e_str(" returned"),
    ]);
    declaration
        .method(constructor.body(store))
        // php-src's verify_bool_return_type_userland_calls().
        .method(
            method("bool")
                .param("answer", t_mixed())
                .returns(TypeExpr::Bool)
                .body(vec![
                    when(is("answer", e_bool(true)), vec![s_return(e_bool(true))]),
                    when(is("answer", e_bool(false)), vec![s_return(e_bool(false))]),
                    when(
                        either(is("answer", e_int(0)), is("answer", e_neg(e_int(1)))),
                        vec![
                            raise(concat(vec![e_static_prop(STATE, "handlerAt"), returned.clone()]), "E_DEPRECATED"),
                            s_return(is("answer", e_int(0))),
                        ],
                    ),
                    s_throw(e_new("TypeError", vec![returned])),
                ]),
        )
        .method(
            method("has")
                .param("method", TypeExpr::Str)
                .returns(TypeExpr::Bool)
                .body(vec![
                    when(is("method", e_str("validateId")), vec![s_return(given("validateIdCb"))]),
                    when(is("method", e_str("updateTimestamp")), vec![s_return(given("updateTimestampCb"))]),
                    s_return(given("createSidCb")),
                ]),
        )
        .method(
            method("open")
                .param("path", TypeExpr::Str)
                .param("name", TypeExpr::Str)
                .returns(TypeExpr::Bool)
                .body(vec![return_checked("openCb", vec![e_var("path"), e_var("name")])]),
        )
        .method(method("close").returns(TypeExpr::Bool).body(vec![return_checked("closeCb", vec![])]))
        .method(
            method("read")
                .param("id", TypeExpr::Str)
                .returns(string_or_false())
                .body(vec![
                    s_assign("answer", callback("readCb", vec![e_var("id")])),
                    when(
                        e_call("is_string", vec![e_var("answer")]),
                        vec![s_return(e_cast(CastType::String, e_var("answer")))],
                    ),
                    s_return(e_bool(false)),
                ]),
        )
        .method(
            method("write")
                .param("id", TypeExpr::Str)
                .param("data", TypeExpr::Str)
                .returns(TypeExpr::Bool)
                .body(vec![return_checked("writeCb", vec![e_var("id"), e_var("data")])]),
        )
        .method(
            method("destroy")
                .param("id", TypeExpr::Str)
                .returns(TypeExpr::Bool)
                .body(vec![return_checked("destroyCb", vec![e_var("id")])]),
        )
        .method(
            method("gc")
                .param("max_lifetime", TypeExpr::Int)
                .returns(t_union(vec![TypeExpr::Int, TypeExpr::False]))
                .body(vec![
                    s_assign("answer", callback("gcCb", vec![e_var("max_lifetime")])),
                    when(
                        either(e_call("is_int", vec![e_var("answer")]), is("answer", e_bool(true))),
                        vec![s_return(e_cast(CastType::Int, e_var("answer")))],
                    ),
                    s_return(e_bool(false)),
                ]),
        )
        .method(
            method("create_sid")
                .returns(TypeExpr::Str)
                .body(vec![
                    when(e_not(given("createSidCb")), vec![s_return(bridge("create_id", vec![e_str("")]))]),
                    s_assign("answer", callback("createSidCb", vec![])),
                    when(
                        e_not(e_call("is_string", vec![e_var("answer")])),
                        vec![s_throw(e_new("Error", vec![e_str("Session id must be a string")]))],
                    ),
                    s_return(e_cast(CastType::String, e_var("answer"))),
                ]),
        )
        .method(
            method("validateId")
                .param("id", TypeExpr::Str)
                .returns(TypeExpr::Bool)
                .body(vec![
                    when(e_not(given("validateIdCb")), vec![s_return(e_bool(true))]),
                    return_checked("validateIdCb", vec![e_var("id")]),
                ]),
        )
        .method(
            method("updateTimestamp")
                .param("id", TypeExpr::Str)
                .param("data", TypeExpr::Str)
                .returns(TypeExpr::Bool)
                .body(vec![
                    when(
                        e_not(given("updateTimestampCb")),
                        vec![return_checked("writeCb", vec![e_var("id"), e_var("data")])],
                    ),
                    return_checked("updateTimestampCb", vec![e_var("id"), e_var("data")]),
                ]),
        )
        .build()
}

/// `__elephc_session_check_callback($callback, $position, $name)` — throws PHP's `TypeError` for
/// an argument that is not callable.
fn decl_fn_check_callback() -> Stmt {
    let why = |parts: Vec<Expr>| s_assign("why", concat(parts));
    let first = || e_index(e_var("callback"), e_int(0));
    let second = || e_index(e_var("callback"), e_int(1));
    let missing_function = why(vec![e_str("function \""), e_var("callback"), e_str("\" not found or invalid function name")]);
    let missing_class = |name: Expr| why(vec![e_str("class \""), name, e_str("\" not found")]);
    function("__elephc_session_check_callback")
        .param("callback", t_mixed())
        .param("position", TypeExpr::Int)
        .param("name", TypeExpr::Str)
        .returns(TypeExpr::Void)
        .body(vec![
            when(e_call("is_callable", vec![e_var("callback")]), vec![s_return_void()]),
            s_assign("why", e_str("no array or string given")),
            when(
                e_call("is_string", vec![e_var("callback")]),
                vec![
                    s_assign("scope", e_call("strpos", vec![e_var("callback"), e_str("::")])),
                    s_if(
                        is("scope", e_bool(false)),
                        vec![missing_function],
                        vec![],
                        Some(vec![missing_class(e_call(
                            "substr",
                            vec![e_var("callback"), e_int(0), e_cast(CastType::Int, e_var("scope"))],
                        ))]),
                    ),
                ],
            ),
            when(
                e_call("is_array", vec![e_var("callback")]),
                vec![s_if(
                    e_binop(e_call("count", vec![e_var("callback")]), BinOp::StrictNotEq, e_int(2)),
                    vec![s_assign("why", e_str("array callback must have exactly two members"))],
                    vec![],
                    Some(vec![s_if(
                        both(
                            e_not(e_call("is_string", vec![first()])),
                            e_not(e_call("is_object", vec![first()])),
                        ),
                        vec![s_assign("why", e_str("first array member is not a valid class name or object"))],
                        vec![],
                        Some(vec![s_if(
                            e_not(e_call("is_string", vec![second()])),
                            vec![s_assign("why", e_str("second array member is not a valid method"))],
                            vec![],
                            Some(vec![s_if(
                                e_call("is_string", vec![first()]),
                                vec![missing_class(first())],
                                vec![],
                                Some(vec![why(vec![
                                    e_str("class "),
                                    e_call("get_debug_type", vec![first()]),
                                    e_str(" does not have a method \""),
                                    second(),
                                    e_str("\""),
                                ])]),
                            )]),
                        )]),
                    )]),
                )],
            ),
            s_throw(e_new("TypeError", vec![concat(vec![
                e_str("session_set_save_handler(): Argument #"),
                e_cast(CastType::String, e_var("position")),
                e_str(" ($"),
                e_var("name"),
                e_str(") must be a valid callback, "),
                e_var("why"),
            ])])),
        ])
        .build()
}

/// Registers `value` as the handler, marking the setting as changed by this request.
fn register(value: Expr) -> Vec<Stmt> {
    vec![
        when(
            e_binop(e_static_prop(STATE, "handler"), BinOp::StrictEq, e_null()),
            vec![
                s_static_prop_array_assign(STATE, "modifiedIni", e_str("session.save_handler"), e_str("files")),
                super::build::session_upload_progress_guard(e_bool(true)),
            ],
        ),
        s_static_prop_assign(STATE, "handler", value),
    ]
}

/// `session_set_save_handler()`: an object with an optional shutdown flag, or six to nine callbacks.
///
/// Every parameter is `mixed`: PHP declares none of their types, and the checker would otherwise
/// give each one the type of a single call.
fn decl_fn_session_set_save_handler() -> Stmt {
    const NAME: &str = "session_set_save_handler";
    let guards = || setting_guards(NAME, "Session save handler", None, None);
    let mut declaration = function(NAME)
        .param("open", t_mixed())
        .param_default("close", t_mixed(), e_bool(true));
    for (param, _) in &CALLBACKS[2..] {
        declaration = declaration.param_default(param, t_mixed(), e_null());
    }
    let mut with_object = vec![when(
        e_not(e_instance_of(e_var("open"), "SessionHandlerInterface")),
        vec![s_throw(e_new("TypeError", vec![concat(vec![
            e_str("session_set_save_handler(): Argument #1 ($open) must be of type SessionHandlerInterface, "),
            e_call("get_debug_type", vec![e_var("open")]),
            e_str(" given"),
        ])]))],
    )];
    with_object.extend(guards());
    with_object.extend(register(e_var("open")));
    with_object.push(s_static_prop_assign(STATE, "shutdown", e_cast(CastType::Bool, e_var("close"))));
    with_object.push(s_return(e_bool(true)));

    let mut body = vec![
        when(both(is("read", e_null()), is("write", e_null())), with_object),
        when(
            since(80400),
            vec![raise(
                e_str("session_set_save_handler(): Providing individual callbacks instead of an object implementing SessionHandlerInterface is deprecated"),
                "E_DEPRECATED",
            )],
        ),
    ];
    for given in 3..MANDATORY {
        body.push(when(
            is(CALLBACKS[given].0, e_null()),
            vec![s_throw(e_new("ArgumentCountError", vec![e_str(&format!(
                "session_set_save_handler() expects at least {MANDATORY} arguments, {given} given"
            ))]))],
        ));
    }
    for (index, (param, _)) in CALLBACKS.iter().enumerate() {
        let check = s_expr(e_call(
            "__elephc_session_check_callback",
            vec![e_var(param), e_int(index as i64 + 1), e_str(param)],
        ));
        body.push(if index < MANDATORY { check } else { when(e_not(is(param, e_null())), vec![check]) });
    }
    body.extend(guards());
    // php-src keeps an optional callback of the previous call when this one gives none.
    body.push(s_assign("previous", e_static_prop(STATE, "handler")));
    body.push(when(
        e_instance_of(e_var("previous"), CALLABLE_HANDLER),
        CALLBACKS[MANDATORY..]
            .iter()
            .map(|(param, prop)| {
                when(is(param, e_null()), vec![s_assign(param, e_prop(e_var("previous"), prop))])
            })
            .collect(),
    ));
    body.extend(register(e_new(
        CALLABLE_HANDLER,
        CALLBACKS.iter().map(|(param, _)| e_var(param)).collect(),
    )));
    // php-src leaves the save to the end of the request, after the destructors.
    body.push(s_static_prop_assign(STATE, "shutdown", e_bool(false)));
    body.push(s_return(e_bool(true)));
    declaration.returns(TypeExpr::Bool).body(body).build()
}

/// The state every step shares: the handler, whether it is running, and the prefix of the
/// warnings raised on its behalf.
pub(super) fn state_props(
    class: crate::synthetic_class::ClassBuilder,
) -> crate::synthetic_class::ClassBuilder {
    class
        .static_prop("handler", t_nullable(t_class("SessionHandlerInterface")), Some(e_null()))
        .static_prop("inHandler", TypeExpr::Bool, Some(e_bool(false)))
        .static_prop("handlerAt", TypeExpr::Str, Some(e_str("")))
}
