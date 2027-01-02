//! Purpose:
//! Builds the PHP functions that turn `$_SESSION` into stored bytes and back, and the ones that
//! end a session.
//!
//! Called from:
//! - `crate::web_prelude::build`, which lists these declarations in the web prelude.
//!
//! Key details:
//! - A session is serialized as one array and then converted to the configured format by the web
//!   bridge, so an object kept under two keys stays one object, as in php-src.
//! - A routine that warns takes `$at`, the prefix php-src puts before its messages, such as
//!   `session_write_close(): `. The end of a request uses [`SHUTDOWN_PREFIX`].
//! - Data that cannot be decoded destroys the session: `__elephc_session_decode()` then answers
//!   `false` and `session_start()` fails.

use crate::parser::ast::{BinOp, CastType, Expr, Stmt, TypeExpr};
use crate::synthetic_class::{
    e_array, e_array_assoc, e_binop, e_bool, e_call, e_cast, e_const, e_index, e_instance_of, e_int,
    e_new, e_not, e_null, e_static_prop, e_str, e_ternary, e_var, function, s_array_assign, s_assign,
    s_continue, s_expr, s_foreach, s_if, s_return, s_static_prop_assign, s_throw, s_try, t_array, t_union,
};
use crate::web_prelude::session_handlers::{call_user, user_has};
use crate::web_prelude::{SESSION_END_FN, SESSION_SHUTDOWN_FN};
use crate::web_prelude::session_settings::{both, bridge, concat, is, raise, session_active, since, when};

/// What php-src prints before a warning raised while the request ends.
const SHUTDOWN_PREFIX: &str = "PHP Request Shutdown: ";

/// The class that holds the prelude's session state.
const STATE: &str = "__ElephcSessionState";

/// `$at . "text" . …`, the message of a warning raised on behalf of the caller.
fn at(parts: Vec<Expr>) -> Expr {
    concat(std::iter::once(e_var("at")).chain(parts).collect())
}

/// Reads a state property.
fn state(name: &str) -> Expr {
    e_static_prop(STATE, name)
}

/// Writes a state property.
fn set_state(name: &str, value: Expr) -> Stmt {
    s_static_prop_assign(STATE, name, value)
}

/// `$h instanceof SessionHandlerInterface`.
fn user_handler() -> Expr {
    e_instance_of(e_var("h"), "SessionHandlerInterface")
}

/// Runs one storage step of the user handler on behalf of `at`.
fn handler(step: &str, at: Expr, args: Vec<Expr>) -> Expr {
    call_user(step, at, args)
}

/// `return false` with a warning when no session is active.
fn when_inactive(message: Option<&str>) -> Stmt {
    let mut body: Vec<Stmt> = message.map(|text| raise(e_str(text), "E_WARNING")).into_iter().collect();
    body.push(s_return(e_bool(false)));
    when(e_not(session_active()), body)
}

/// Marks the session as closed.
fn close_state() -> Stmt {
    s_expr(bridge("set_status", vec![e_const("PHP_SESSION_NONE")]))
}

/// `__elephc_session_convert($data, $binary, $wire)` — one array to session entries, or back.
pub(super) fn decl_fn_convert() -> Stmt {
    let convert = |name: &str| {
        s_assign("out", bridge(name, vec![e_var("ptr"), e_var("len"), e_var("binary")]))
    };
    function("__elephc_session_convert")
        .param("data", TypeExpr::Str)
        .param("binary", TypeExpr::Int)
        .param("wire", TypeExpr::Bool)
        .returns(TypeExpr::Str)
        .body(vec![
            s_assign("len", e_call("strlen", vec![e_var("data")])),
            s_assign("ptr", e_call("__elephc_session_stage_bytes", vec![e_var("data")])),
            s_if(
                e_var("wire"),
                vec![convert("array_to_wire")],
                vec![],
                Some(vec![convert("wire_to_array")]),
            ),
            s_return(e_call(
                "__elephc_session_copy_bytes",
                vec![e_var("out"), bridge("data_len", vec![])],
            )),
        ])
        .build()
}

/// `__elephc_session_encode($at)` — `$_SESSION` in the configured format, or `false`.
///
/// Every key is read before any value is serialized, so a `__serialize()` that replaces
/// `$_SESSION` does not change what is written (php-src GH-16590).
pub(super) fn decl_fn_encode() -> Stmt {
    function("__elephc_session_encode")
        .param("at", TypeExpr::Str)
        .returns(t_union(vec![TypeExpr::Str, TypeExpr::False]))
        .body(vec![
            s_assign("format", bridge("get_serialize_handler", vec![])),
            when(
                is("format", e_str("php_serialize")),
                vec![s_return(e_call("serialize", vec![e_var("_SESSION")]))],
            ),
            s_assign("binary", e_ternary(is("format", e_str("php_binary")), e_int(1), e_int(0))),
            // A copy, then entries taken out of it: assigning them one by one would drop the
            // references two entries share, which the serializer writes as `R:`.
            s_assign("entries", e_var("_SESSION")),
            s_foreach(
                e_var("_SESSION"),
                Some("key"),
                "value",
                vec![
                    when(
                        e_call("is_int", vec![e_var("key")]),
                        vec![
                            raise(at(vec![e_str("Skipping numeric key "), e_var("key")]), "E_WARNING"),
                            drop_entry(),
                            s_continue(1),
                        ],
                    ),
                    // Left out before anything is serialized, as php-src does: a skipped value
                    // must not take a reference slot that a later `r:` would then point past.
                    when(
                        both(
                            is("binary", e_int(1)),
                            e_binop(
                                e_call("strlen", vec![e_cast(CastType::String, e_var("key"))]),
                                BinOp::Gt,
                                e_int(127),
                            ),
                        ),
                        vec![drop_entry(), s_continue(1)],
                    ),
                    when(
                        both(
                            is("binary", e_int(0)),
                            e_binop(
                                e_call("strpos", vec![e_cast(CastType::String, e_var("key")), e_str("|")]),
                                BinOp::StrictNotEq,
                                e_bool(false),
                            ),
                        ),
                        vec![
                            when(
                                since(80500),
                                vec![raise(
                                    at(vec![
                                        e_str("Failed to write session data. Data contains invalid key \""),
                                        e_var("key"),
                                        e_str("\""),
                                    ]),
                                    "E_WARNING",
                                )],
                            ),
                            s_return(e_bool(false)),
                        ],
                    ),
                ],
            ),
            // php-src has no text for a session without entries.
            when(is("entries", e_array(vec![])), vec![s_return(e_bool(false))]),
            // The entries share one numbering, and the array that holds them is no part of it.
            s_expr(e_call("__elephc_session_root_unnumbered", vec![e_int(1), e_int(0)])),
            s_return(e_call(
                "__elephc_session_convert",
                vec![e_call("serialize", vec![e_var("entries")]), e_var("binary"), e_bool(true)],
            )),
        ])
        .build()
}

/// `unset($entries[$key])`, for an entry the storage format leaves out.
fn drop_entry() -> Stmt {
    s_expr(e_call("unset", vec![e_index(e_var("entries"), e_var("key"))]))
}

/// `__elephc_session_decode($raw, $at)` — fills `$_SESSION` from stored data.
pub(super) fn decl_fn_decode() -> Stmt {
    function("__elephc_session_decode")
        .param("raw", TypeExpr::Str)
        .param("at", TypeExpr::Str)
        .returns(TypeExpr::Bool)
        .body(vec![
            when(is("raw", e_str("")), vec![s_return(e_bool(true))]),
            s_assign("format", bridge("get_serialize_handler", vec![])),
            s_assign("whole", is("format", e_str("php_serialize"))),
            s_if(
                e_var("whole"),
                vec![
                    s_assign("array", e_var("raw")),
                    s_assign("len", e_call("strlen", vec![e_var("raw")])),
                    s_assign("ptr", e_call("__elephc_session_stage_bytes", vec![e_var("raw")])),
                    s_assign(
                        "ok",
                        e_binop(
                            bridge("wire_complete", vec![e_var("ptr"), e_var("len")]),
                            BinOp::StrictEq,
                            e_int(1),
                        ),
                    ),
                ],
                vec![],
                Some(vec![
                    s_assign(
                        "array",
                        e_call(
                            "__elephc_session_convert",
                            vec![
                                e_var("raw"),
                                e_ternary(is("format", e_str("php_binary")), e_int(1), e_int(0)),
                                e_bool(false),
                            ],
                        ),
                    ),
                    s_assign("ok", e_not(is("array", e_str("")))),
                ]),
            ),
            when(
                e_var("ok"),
                vec![
                    when(
                        e_not(e_var("whole")),
                        vec![s_expr(e_call(
                            "__elephc_session_root_unnumbered",
                            vec![e_int(0), e_int(1)],
                        ))],
                    ),
                    s_assign("decoded", e_call("unserialize", vec![e_var("array")])),
                    s_assign(
                        "ok",
                        e_binop(
                            e_not(is("decoded", e_bool(false))),
                            BinOp::Or,
                            is("array", e_str("b:0;")),
                        ),
                    ),
                    when(
                        e_var("ok"),
                        vec![
                            // The other formats add their entries to the array that is there.
                            when(e_var("whole"), vec![s_assign("_SESSION", e_array(vec![]))]),
                            when(
                                e_call("is_array", vec![e_var("decoded")]),
                                vec![s_if(
                                    is("_SESSION", e_array(vec![])),
                                    // Assigned whole, so entries that share a reference still do.
                                    vec![s_assign("_SESSION", e_var("decoded"))],
                                    vec![],
                                    Some(vec![
                                        s_assign("kept", e_var("_SESSION")),
                                        s_assign("_SESSION", e_var("decoded")),
                                        s_assign("_SESSION", e_call("array_replace", vec![e_var("kept"), e_var("_SESSION")])),
                                    ]),
                                )],
                            ),
                            s_return(e_bool(true)),
                        ],
                    ),
                ],
            ),
            s_expr(e_call("session_destroy", vec![])),
            s_assign("_SESSION", e_array(vec![])),
            set_state("hasVars", e_bool(true)),
            raise(
                at(vec![e_str("Failed to decode session object. Session has been destroyed")]),
                "E_WARNING",
            ),
            s_return(e_bool(false)),
        ])
        .build()
}

/// `session_encode()`.
pub(super) fn decl_fn_session_encode() -> Stmt {
    function("session_encode")
        .returns(t_union(vec![TypeExpr::Str, TypeExpr::False]))
        .body(vec![
            when(
                e_not(state("hasVars")),
                vec![
                    raise(e_str("session_encode(): Cannot encode non-existent session"), "E_WARNING"),
                    s_return(e_bool(false)),
                ],
            ),
            s_return(e_call("__elephc_session_encode", vec![e_str("session_encode(): ")])),
        ])
        .build()
}

/// `session_decode()`.
pub(super) fn decl_fn_session_decode() -> Stmt {
    function("session_decode")
        .param("data", TypeExpr::Str)
        .returns(TypeExpr::Bool)
        .body(vec![
            when_inactive(Some(
                "session_decode(): Session data cannot be decoded when there is no active session",
            )),
            s_return(e_call("__elephc_session_decode", vec![e_var("data"), e_str("session_decode(): ")])),
        ])
        .build()
}

/// `__elephc_session_storage_warning($at, $message)` — why the storage refused, when the files
/// handler said, and then what the session extension makes of it.
///
/// `%s` in `$message` stands for the storage module and is followed by the save path.
pub(super) fn decl_fn_storage_warning() -> Stmt {
    function("__elephc_session_storage_warning")
        .param("at", TypeExpr::Str)
        .param("message", TypeExpr::Str)
        .returns(TypeExpr::Void)
        .body(vec![
            s_assign("why", bridge("file_warning", vec![])),
            when(
                e_not(is("why", e_str(""))),
                vec![raise(at(vec![e_var("why")]), "E_WARNING")],
            ),
            s_assign("module", e_ternary(
                e_binop(state("handler"), BinOp::StrictEq, e_null()),
                e_str("files"),
                e_str("user"),
            )),
            raise(
                at(vec![
                    e_var("message"),
                    e_str(": "),
                    e_var("module"),
                    e_str(" (path: "),
                    bridge("get_save_path", vec![]),
                    e_str(")"),
                ]),
                "E_WARNING",
            ),
        ])
        .build()
}

/// `__elephc_session_save($at)` — writes the active session and closes it.
pub(super) fn decl_fn_save() -> Stmt {
    let unchanged = |snapshot: Expr| {
        both(
            e_binop(bridge("get_lazy_write", vec![]), BinOp::StrictEq, e_int(1)),
            e_binop(e_var("data"), BinOp::StrictEq, snapshot),
        )
    };
    let failure = |handler: Vec<Expr>| {
        let mut parts = vec![
            e_str("Failed to write session data using user defined save handler. (session.save_path: "),
            e_var("path"),
            e_str(", handler: "),
        ];
        parts.extend(handler);
        parts.push(e_str(")"));
        raise(at(parts), "E_WARNING")
    };
    function("__elephc_session_save")
        .param("at", TypeExpr::Str)
        .returns(TypeExpr::Bool)
        .body(vec![
            when_inactive(None),
            s_assign("id", bridge("get_id", vec![])),
            s_assign("path", bridge("get_save_path", vec![])),
            s_assign("h", state("handler")),
            s_assign("encoded", e_call("__elephc_session_encode", vec![e_var("at")])),
            // php-src stores an empty session when the data cannot be encoded.
            s_assign("known", e_not(is("encoded", e_bool(false)))),
            s_assign("data", e_ternary(e_var("known"), e_cast(CastType::String, e_var("encoded")), e_str(""))),
            s_if(
                user_handler(),
                vec![
                    s_assign("method", e_str("write")),
                    when(
                        both(both(e_var("known"), state("snapshotValid")), unchanged(state("snapshot"))),
                        vec![when(
                            user_has("updateTimestamp"),
                            vec![s_assign("method", e_str("updateTimestamp"))],
                        )],
                    ),
                    s_assign("ok", e_bool(false)),
                    s_if(
                        is("method", e_str("write")),
                        vec![s_assign("ok", handler("write", e_var("at"), vec![e_var("id"), e_var("data")]))],
                        vec![],
                        Some(vec![s_assign("ok", handler("update", e_var("at"), vec![e_var("id"), e_var("data")]))]),
                    ),
                    when(
                        e_not(e_var("ok")),
                        vec![s_if(
                            e_instance_of(e_var("h"), "__ElephcCallableSessionHandler"),
                            vec![failure(vec![e_ternary(
                                is("method", e_str("write")),
                                e_str("write"),
                                e_str("update_timestamp"),
                            )])],
                            vec![],
                            Some(vec![failure(vec![
                                e_call("get_class", vec![e_var("h")]),
                                e_str("::"),
                                e_var("method"),
                            ])]),
                        )],
                    ),
                    // A `session_destroy()` made by the handler has already closed the storage.
                    when(session_active(), vec![s_expr(handler("close", e_var("at"), vec![]))]),
                ],
                vec![],
                Some(vec![s_if(
                    both(e_var("known"), unchanged(e_call("__elephc_session_snapshot_bytes", vec![]))),
                    vec![s_expr(bridge("touch", vec![e_var("id"), e_var("path")]))],
                    vec![],
                    Some(vec![when(
                        e_binop(
                            e_call("__elephc_session_write_file", vec![e_var("id"), e_var("path"), e_var("data")]),
                            BinOp::StrictNotEq,
                            e_int(1),
                        ),
                        vec![
                            s_assign("why", bridge("file_warning", vec![])),
                            when(
                                e_not(is("why", e_str(""))),
                                vec![raise(at(vec![e_var("why")]), "E_WARNING")],
                            ),
                            raise(
                                at(vec![
                                    e_str("Failed to write session data (files). Please verify that the current setting of session.save_path is correct ("),
                                    e_var("path"),
                                    e_str(")"),
                                ]),
                                "E_WARNING",
                            ),
                        ],
                    )]),
                )]),
            ),
            close_state(),
            s_return(e_bool(true)),
        ])
        .build()
}

/// Saves the active session from the request epilogue, on behalf of `at`.
///
/// An `exit()` or an exception raised by the user handler ends here: the epilogue goes on, as
/// PHP's request shutdown does.
fn save_at_end(at: &str, then: Vec<Stmt>) -> Vec<Stmt> {
    let mut steps = vec![when(
        session_active(),
        vec![s_expr(e_call("__elephc_session_save", vec![e_str(at)]))],
    )];
    steps.extend(then);
    vec![s_try(
        steps,
        vec![(
            vec!["Throwable"],
            Some("thrown"),
            vec![s_expr(e_call("elephc_web_handle_uncaught_exception", vec![])), close_state()],
        )],
        None,
    )]
}

/// `__elephc_session_shutdown()` — runs after the shutdown functions, where php-src calls the
/// `session_write_close()` that `session_register_shutdown()` queued last.
///
/// An `exit()` that left a user handler in the middle of a call closed the session with it.
pub(super) fn decl_fn_shutdown() -> Stmt {
    let mut body = vec![when(
        state("inHandler"),
        vec![set_state("inHandler", e_bool(false)), close_state()],
    )];
    body.push(when(
        both(e_binop(state("handler"), BinOp::StrictNotEq, e_null()), state("shutdown")),
        save_at_end("session_write_close(): ", vec![]),
    ));
    function(SESSION_SHUTDOWN_FN).returns(TypeExpr::Void).body(body).build()
}

/// `__elephc_session_request_end()` — runs after the destructors, as php-src's request shutdown
/// of the extension: saves a session that is still active, then drops the user handler.
pub(super) fn decl_fn_request_end() -> Stmt {
    function(SESSION_END_FN)
        .returns(TypeExpr::Void)
        .body(save_at_end(SHUTDOWN_PREFIX, vec![set_state("handler", e_null())]))
        .build()
}

/// `session_write_close()` or its alias `session_commit()`.
pub(super) fn decl_fn_close_alias(name: &str) -> Stmt {
    function(name)
        .returns(TypeExpr::Bool)
        .body(vec![s_return(e_call("__elephc_session_save", vec![e_str(&format!("{name}(): "))]))])
        .build()
}

/// `session_destroy()`.
pub(super) fn decl_fn_session_destroy() -> Stmt {
    function("session_destroy")
        .returns(TypeExpr::Bool)
        .body(vec![
            when_inactive(Some("session_destroy(): Trying to destroy uninitialized session")),
            set_state("startedFile", e_str("")),
            s_assign("id", bridge("get_id", vec![])),
            s_assign("path", bridge("get_save_path", vec![])),
            s_assign("h", state("handler")),
            s_if(
                user_handler(),
                vec![s_assign("ok", handler("destroy", e_str("session_destroy(): "), vec![e_var("id")]))],
                vec![],
                Some(vec![s_assign(
                    "ok",
                    e_binop(
                        bridge("destroy", vec![e_var("id"), e_var("path")]),
                        BinOp::StrictEq,
                        e_int(1),
                    ),
                )]),
            ),
            when(
                e_not(e_var("ok")),
                vec![raise(e_str("session_destroy(): Session object destruction failed"), "E_WARNING")],
            ),
            when(user_handler(), vec![s_expr(handler("close", e_str("session_destroy(): "), vec![]))]),
            close_state(),
            s_expr(bridge("clear_id", vec![])),
            set_state("hasVars", e_bool(false)),
            s_return(e_var("ok")),
        ])
        .build()
}

/// `__elephc_session_parent_open($method)` — refuses a call to `SessionHandler` that php-src's
/// default storage would refuse, and tells whether that storage is open.
pub(super) fn decl_fn_parent_open() -> Stmt {
    function("__elephc_session_parent_open")
        .param("method", TypeExpr::Str)
        .returns(TypeExpr::Bool)
        .body(vec![
            when(
                e_not(session_active()),
                vec![s_throw(e_new("Error", vec![e_str("Session is not active")]))],
            ),
            when(
                both(e_not(is("method", e_str(""))), e_not(state("parentOpen"))),
                vec![raise(
                    concat(vec![
                        e_str("SessionHandler::"),
                        e_var("method"),
                        e_str("(): Parent session handler is not open"),
                    ]),
                    "E_WARNING",
                )],
            ),
            s_return(state("parentOpen")),
        ])
        .build()
}

/// `__elephc_session_request_id($source, $name)` — the session ID a request array carries, or `""`.
/// Only a string counts: `PHPSESSID[]=x` is ignored (php-src bug66827).
pub(super) fn decl_fn_request_id() -> Stmt {
    function("__elephc_session_request_id")
        .param("source", t_array())
        .param("name", TypeExpr::Str)
        .returns(TypeExpr::Str)
        .body(vec![
            when(
                e_call("isset", vec![e_index(e_var("source"), e_var("name"))]),
                vec![
                    s_assign("id", e_index(e_var("source"), e_var("name"))),
                    when(
                        e_call("is_string", vec![e_var("id")]),
                        vec![s_return(e_cast(CastType::String, e_var("id")))],
                    ),
                ],
            ),
            s_return(e_str("")),
        ])
        .build()
}

/// Reads the `SID` constant, which name resolution turns into this call under `--web`:
///
/// ```php
/// function __elephc_session_sid(): string {
///     if (elephc_web_session_sid_defined() === 0) { throw new Error('Undefined constant "SID"'); }
///     // Since 8.4: "Constant SID is deprecated since 8.4, …".
///     return elephc_web_session_sid();
/// }
/// ```
pub(super) fn decl_fn_sid() -> Stmt {
    function(crate::web_prelude::SID_FUNCTION)
        .returns(TypeExpr::Str)
        .body(vec![
            when(
                e_binop(bridge("sid_defined", vec![]), BinOp::StrictEq, e_int(0)),
                vec![s_throw(e_new("Error", vec![e_str("Undefined constant \"SID\"")]))],
            ),
            when(
                since(80400),
                vec![raise(
                    e_str("Constant SID is deprecated since 8.4, as GET/POST sessions were deprecated"),
                    "E_DEPRECATED",
                )],
            ),
            s_return(bridge("sid", vec![])),
        ])
        .build()
}

/// Answers `defined("SID")`, which name resolution turns into this call under `--web`:
///
/// ```php
/// function __elephc_session_sid_is_defined(): bool {
///     return elephc_web_session_sid_defined() !== 0;
/// }
/// ```
pub(super) fn decl_fn_sid_is_defined() -> Stmt {
    function(crate::web_prelude::SID_DEFINED_FUNCTION)
        .returns(TypeExpr::Bool)
        .returning(e_binop(bridge("sid_defined", vec![]), BinOp::StrictNotEq, e_int(0)))
        .build()
}

/// Gives a `get_defined_constants()` result the request's `SID`, flat or categorized:
///
/// ```php
/// function __elephc_session_sid_listing(array $all): array {
///     $hidden = ['SID' => 0];
///     if (isset($all['Core'])) {
///         $all['Core'] = array_diff_key((array) $all['Core'], $hidden);
///         if (elephc_web_session_sid_defined() !== 0) { $all['session'] = ['SID' => elephc_web_session_sid()]; }
///         return $all;
///     }
///     $all = array_diff_key($all, $hidden);
///     if (elephc_web_session_sid_defined() !== 0) { $all['SID'] = elephc_web_session_sid(); }
///     return $all;
/// }
/// ```
pub(super) fn decl_fn_sid_listing() -> Stmt {
    let hidden = || e_array_assoc(vec![(e_str("SID"), e_int(0))]);
    let defined = || e_binop(bridge("sid_defined", vec![]), BinOp::StrictNotEq, e_int(0));
    function(crate::web_prelude::SID_LISTING_FUNCTION)
        .param("all", t_array())
        .returns(t_array())
        .body(vec![
            when(
                e_call("isset", vec![e_index(e_var("all"), e_str("Core"))]),
                vec![
                    s_array_assign(
                        "all",
                        e_str("Core"),
                        e_call(
                            "array_diff_key",
                            vec![e_cast(CastType::Array, e_index(e_var("all"), e_str("Core"))), hidden()],
                        ),
                    ),
                    when(
                        defined(),
                        vec![s_array_assign(
                            "all",
                            e_str("session"),
                            e_array_assoc(vec![(e_str("SID"), bridge("sid", vec![]))]),
                        )],
                    ),
                    s_return(e_var("all")),
                ],
            ),
            s_assign("all", e_call("array_diff_key", vec![e_var("all"), hidden()])),
            when(defined(), vec![s_array_assign("all", e_str("SID"), bridge("sid", vec![]))]),
            s_return(e_var("all")),
        ])
        .build()
}
