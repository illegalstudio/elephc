//! Purpose:
//! Builds the PHP functions that change session settings, and the one routine that applies any
//! `session.*` directive at run time.
//!
//! Called from:
//! - `crate::web_prelude::build`, which lists these declarations in the web prelude.
//!
//! Key details:
//! - `__elephc_session_ini_apply()` plays the part of php-src's `session.*` modify handlers.
//!   `ini_set()`, the options of `session_start()` and every setter call it, so they refuse and
//!   warn alike.
//! - Each option of `session_start()` takes effect at once, in order: a warning displayed by one
//!   sends the headers, and the options after it are refused.
//! - PHP 8.5 names where output started, or where the session did, in these warnings.

use crate::parser::ast::{BinOp, CastType, Expr, Stmt, TypeExpr};
use crate::synthetic_class::{
    e_array, e_binop, e_bool, e_call, e_cast, e_const, e_index, e_int, e_new, e_not, e_null, e_post_inc,
    e_static_prop, e_str, e_ternary, e_var, function, s_assign, s_continue, s_expr, s_foreach,
    s_if, s_return, s_static_prop_array_assign, s_static_prop_assign, s_throw, t_array, t_mixed,
    t_nullable, t_union,
};

/// The rule every setter shares since PHP 8.5.13 (CVE-2026-115560).
const UPLOAD_PROGRESS_RULE: &str =
    "Session ini settings cannot be changed at runtime when session.upload_progress.enabled is On";

/// Concatenates `parts` from left to right.
pub(super) fn concat(parts: Vec<Expr>) -> Expr {
    parts
        .into_iter()
        .reduce(|left, right| e_binop(left, BinOp::Concat, right))
        .unwrap_or_else(|| e_str(""))
}

/// `if ($condition) { ...body }`.
pub(super) fn when(condition: Expr, body: Vec<Stmt>) -> Stmt {
    s_if(condition, body, vec![], None)
}

/// `$name === <value>`.
pub(super) fn is(name: &str, value: Expr) -> Expr {
    e_binop(e_var(name), BinOp::StrictEq, value)
}

/// Joins two conditions with `&&`.
pub(super) fn both(left: Expr, right: Expr) -> Expr {
    e_binop(left, BinOp::And, right)
}

/// True when the emulated PHP version is at least `id`.
pub(super) fn since(id: i64) -> Expr {
    e_binop(e_call("__elephc_php_version_id", vec![]), BinOp::GtEq, e_int(id))
}

/// Calls the extern getter or setter `elephc_web_session_<name>`.
pub(super) fn bridge(name: &str, args: Vec<Expr>) -> Expr {
    e_call(&format!("elephc_web_session_{name}"), args)
}

/// Raises `message` at `level`.
pub(super) fn raise(message: Expr, level: &str) -> Stmt {
    s_expr(e_call("__elephc_web_trigger_error", vec![message, e_const(level)]))
}

/// Raises `message` as a warning and answers `false`.
fn refuse(message: Expr) -> Vec<Stmt> {
    vec![raise(message, "E_WARNING"), s_return(e_bool(false))]
}

/// True while a session is active.
pub(super) fn session_active() -> Expr {
    e_binop(bridge("get_status", vec![]), BinOp::StrictEq, e_const("PHP_SESSION_ACTIVE"))
}

/// `text` followed by where output started.
pub(super) fn sent_from(text: Expr) -> Expr {
    concat(vec![
        text,
        e_str(" after headers have already been sent"),
        e_call("__elephc_session_sent_from", vec![]),
    ])
}

/// `text` followed by where the session was started. `always` is for the one message that already
/// named the place before PHP 8.5.
pub(super) fn started_from(text: Expr, always: bool) -> Expr {
    concat(vec![text, e_call("__elephc_session_started_from", vec![e_bool(always)])])
}

/// Refuses to change `what`, such as `Session name`, while a session is active and then once
/// output has been sent.
///
/// `arg` names the parameter that carries the new value: a call without it is a read and always
/// answers. `None` is for a function that only writes. `late` narrows the second refusal.
pub(super) fn setting_guards(
    function: &str,
    what: &str,
    arg: Option<&str>,
    late: Option<Expr>,
) -> Vec<Stmt> {
    let given = |condition: Expr| match arg {
        Some(arg) => both(e_not(is(arg, e_null())), condition),
        None => condition,
    };
    let sent = e_call("__elephc_headers_sent", vec![]);
    let sent = match late {
        Some(late) => both(late, sent),
        None => sent,
    };
    vec![
        when(
            given(session_active()),
            refuse(started_from(
                e_str(&format!("{function}(): {what} cannot be changed when a session is active")),
                false,
            )),
        ),
        when(
            given(sent),
            refuse(sent_from(e_str(&format!("{function}(): {what} cannot be changed")))),
        ),
    ]
}

/// `" (<verb> from FILE on line N)"`.
fn located(verb: &str, file: Expr, line: Expr) -> Expr {
    concat(vec![
        e_str(&format!(" ({verb} from ")),
        file,
        e_str(" on line "),
        e_cast(CastType::String, line),
        e_str(")"),
    ])
}

/// `__elephc_session_sent_from()`: the place output started, or nothing when it is unknown.
pub(super) fn decl_fn_sent_from() -> Stmt {
    function("__elephc_session_sent_from")
        .returns(TypeExpr::Str)
        .body(vec![
            s_assign("line", e_call("__elephc_output_start_line", vec![])),
            when(
                e_binop(e_not(since(80500)), BinOp::Or, is("line", e_int(0))),
                vec![s_return(e_str(""))],
            ),
            s_return(located("sent", e_call("__elephc_output_start_file", vec![]), e_var("line"))),
        ])
        .build()
}

/// `__elephc_session_started_from($always)`: the place the session was started, or that
/// `session.auto_start` did it.
pub(super) fn decl_fn_started_from() -> Stmt {
    let file = || e_static_prop("__ElephcSessionState", "startedFile");
    let line = e_static_prop("__ElephcSessionState", "startedLine");
    function("__elephc_session_started_from")
        .param("always", TypeExpr::Bool)
        .returns(TypeExpr::Str)
        .body(vec![
            when(
                both(e_not(e_var("always")), e_not(since(80500))),
                vec![s_return(e_str(""))],
            ),
            when(
                e_binop(file(), BinOp::StrictNotEq, e_str("")),
                vec![s_return(located("started", file(), line))],
            ),
            when(
                e_binop(bridge("get_auto_start", vec![]), BinOp::StrictEq, e_int(1)),
                vec![s_return(e_str(" (session started automatically)"))],
            ),
            s_return(e_str("")),
        ])
        .build()
}

/// `__elephc_session_ini_bool($value)`: php's `zend_ini_parse_bool()` as 0 or 1.
pub(super) fn decl_fn_ini_bool() -> Stmt {
    let mut truthy = e_binop(e_cast(CastType::Int, e_var("value")), BinOp::StrictNotEq, e_int(0));
    for word in ["on", "yes", "true"] {
        truthy = e_binop(is("word", e_str(word)), BinOp::Or, truthy);
    }
    function("__elephc_session_ini_bool")
        .param("value", TypeExpr::Str)
        .returns(TypeExpr::Int)
        .body(vec![
            s_assign("word", e_call("strtolower", vec![e_var("value")])),
            s_return(e_ternary(truthy, e_int(1), e_int(0))),
        ])
        .build()
}

/// `__elephc_session_bool_text($option, $flag)`: what `ini_get()` answers for a boolean directive.
///
/// php keeps the string `ini_set()` was given and derives the flag from it. The text a script set
/// wins for as long as it still parses to the current flag; otherwise the answer is `1` or `0`.
pub(super) fn decl_fn_bool_text() -> Stmt {
    function("__elephc_session_bool_text")
        .param("option", TypeExpr::Str)
        .param("flag", TypeExpr::Int)
        .returns(TypeExpr::Str)
        .body(vec![
            when(
                e_binop(bridge("bool_text_has", vec![e_var("option")]), BinOp::StrictEq, e_int(1)),
                vec![
                    s_assign("text", bridge("bool_text_get", vec![e_var("option")])),
                    when(
                        e_binop(
                            e_call("__elephc_session_ini_bool", vec![e_var("text")]),
                            BinOp::StrictEq,
                            e_var("flag"),
                        ),
                        vec![s_return(e_var("text"))],
                    ),
                ],
            ),
            s_return(e_ternary(is("flag", e_int(1)), e_str("1"), e_str("0"))),
        ])
        .build()
}

/// The cookie directives, in the order `elephc_web_session_set_cookie_params` takes them.
const COOKIE_SETTINGS: [&str; 7] =
    ["lifetime", "path", "domain", "secure", "partitioned", "httponly", "samesite"];

/// How the text of a directive becomes the argument of its bridge setter.
#[derive(Clone, Copy)]
enum Conversion {
    Text,
    Int,
    Bool,
}

impl Conversion {
    /// Converts `$value`.
    fn of_value(self) -> Expr {
        match self {
            Self::Text => e_var("value"),
            Self::Int => e_cast(CastType::Int, e_var("value")),
            Self::Bool => e_call("__elephc_session_ini_bool", vec![e_var("value")]),
        }
    }
}

/// The directives a setter of their own stores, with that setter's name.
const SETTERS: [(&str, &str, Conversion); 21] = [
    ("name", "set_name", Conversion::Text),
    ("save_path", "set_save_path", Conversion::Text),
    ("cache_limiter", "set_cache_limiter", Conversion::Text),
    ("cache_expire", "set_cache_expire", Conversion::Int),
    ("serialize_handler", "set_serialize_handler", Conversion::Text),
    ("referer_check", "set_referer_check", Conversion::Text),
    ("trans_sid_tags", "set_trans_sid_tags", Conversion::Text),
    ("trans_sid_hosts", "set_trans_sid_hosts", Conversion::Text),
    ("upload_progress.prefix", "set_upload_progress_prefix", Conversion::Text),
    ("upload_progress.name", "set_upload_progress_name", Conversion::Text),
    ("upload_progress.freq", "set_upload_progress_freq", Conversion::Text),
    ("upload_progress.min_freq", "set_upload_progress_min_freq", Conversion::Text),
    ("gc_probability", "set_gc_probability", Conversion::Int),
    ("gc_divisor", "set_gc_divisor", Conversion::Int),
    ("gc_maxlifetime", "set_gc_maxlifetime", Conversion::Int),
    ("sid_length", "set_sid_length", Conversion::Int),
    ("sid_bits_per_character", "set_sid_bits_per_character", Conversion::Int),
    ("use_strict_mode", "set_strict_mode", Conversion::Bool),
    ("use_cookies", "set_use_cookies", Conversion::Bool),
    ("use_only_cookies", "set_use_only_cookies", Conversion::Bool),
    ("lazy_write", "set_lazy_write", Conversion::Bool),
];

/// True when `$option` names directive `session.<name>`.
fn option_is(name: &str) -> Expr {
    is("option", e_str(&format!("session.{name}")))
}

/// Stores one cookie setting: the bridge takes the seven together, so the others are read back.
fn store_cookie_setting(setting: &str) -> Stmt {
    let args = COOKIE_SETTINGS
        .iter()
        .map(|name| match (*name == setting, *name) {
            (false, _) => bridge(&format!("get_cookie_{name}"), vec![]),
            (true, "lifetime") => Conversion::Int.of_value(),
            (true, "secure" | "partitioned" | "httponly") => Conversion::Bool.of_value(),
            (true, _) => Conversion::Text.of_value(),
        })
        .collect();
    s_expr(bridge("set_cookie_params", args))
}

/// `__elephc_session_ini_apply($fn, $option, $value)`: changes one `session.*` directive for `$fn`,
/// with php-src's checks and diagnostics, and answers whether it was accepted.
pub(super) fn decl_fn_ini_apply() -> Stmt {
    let message = |text: &str| concat(vec![e_var("fn"), e_str(&format!("(): {text}"))]);
    let quoted = |before: &str, after: &str| {
        concat(vec![e_var("fn"), e_str(&format!("(): {before} \"")), e_var("value"), e_str(&format!("\" {after}"))])
    };
    let number = || e_cast(CastType::Int, e_var("value"));
    let flag = || Conversion::Bool.of_value();
    let own_module = both(e_not(option_is("trans_sid_tags")), e_not(option_is("trans_sid_hosts")));
    let deprecated = |condition: Expr, text: &str| {
        when(both(since(80400), condition), vec![raise(message(text), "E_DEPRECATED")])
    };
    let mut body = vec![
        when(
            e_binop(
                e_not(e_call("__elephc_is_session_ini", vec![e_var("option")])),
                BinOp::Or,
                e_call("__elephc_session_ini_perdir", vec![e_var("option")]),
            ),
            vec![s_return(e_bool(false))],
        ),
        // The entry counts as modified before its handler runs, so even a rejected change makes a
        // later ini_restore() call the handler.
        when(
            e_not(e_call("isset", vec![e_index(e_static_prop("__ElephcSessionState", "modifiedIni"), e_var("option"))])),
            vec![s_static_prop_array_assign(
                "__ElephcSessionState",
                "modifiedIni",
                e_var("option"),
                e_call("__elephc_ini_get_raw", vec![e_var("option")]),
            )],
        ),
        // The two directives of the URL scanner belong to another module and skip these checks.
        when(
            own_module,
            vec![
                when(
                    e_binop(bridge("get_upload_progress_enabled", vec![]), BinOp::StrictEq, e_int(1)),
                    vec![s_throw(e_new("Error", vec![e_str(UPLOAD_PROGRESS_RULE)]))],
                ),
                when(
                    session_active(),
                    refuse(started_from(
                        message("Session ini settings cannot be changed when a session is active"),
                        false,
                    )),
                ),
                when(
                    e_call("__elephc_headers_sent", vec![]),
                    refuse(sent_from(message("Session ini settings cannot be changed"))),
                ),
            ],
        ),
        when(
            both(option_is("name"), e_not(e_call("__elephc_session_name_valid", vec![e_var("value")]))),
            refuse(quoted(
                "session.name",
                "must not be numeric, empty, contain null bytes or any of the following characters \"=,;.[ \\t\\r\\n\\013\\014\"",
            )),
        ),
        when(
            option_is("save_handler"),
            vec![
                s_assign("module", e_call("strtolower", vec![e_var("value")])),
                when(
                    is("module", e_str("user")),
                    refuse(message("Session save handler \"user\" cannot be set by ini_set()")),
                ),
                when(e_not(is("module", e_str("files"))), refuse(quoted("Session save handler", "cannot be found"))),
                s_static_prop_assign("__ElephcSessionState", "handler", e_null()),
                s_return(e_bool(true)),
            ],
        ),
        when(
            both(
                option_is("serialize_handler"),
                e_not(e_call(
                    "in_array",
                    vec![e_var("value"), e_array(vec![e_str("php"), e_str("php_serialize"), e_str("php_binary")])],
                )),
            ),
            refuse(quoted("Serialization handler", "cannot be found")),
        ),
        when(
            both(option_is("cookie_lifetime"), e_binop(number(), BinOp::Lt, e_int(0))),
            refuse(message("CookieLifetime cannot be negative")),
        ),
        when(
            both(since(80400), both(option_is("gc_probability"), e_binop(number(), BinOp::Lt, e_int(0)))),
            refuse(message("session.gc_probability must be greater than or equal to 0")),
        ),
        when(
            both(since(80400), both(option_is("gc_divisor"), e_binop(number(), BinOp::LtEq, e_int(0)))),
            refuse(message("session.gc_divisor must be greater than 0")),
        ),
        deprecated(
            both(option_is("sid_length"), e_binop(number(), BinOp::StrictNotEq, e_int(32))),
            "session.sid_length INI setting is deprecated",
        ),
        deprecated(
            both(option_is("sid_bits_per_character"), e_binop(number(), BinOp::StrictNotEq, e_int(4))),
            "session.sid_bits_per_character INI setting is deprecated",
        ),
        deprecated(
            both(option_is("use_only_cookies"), e_binop(flag(), BinOp::StrictEq, e_int(0))),
            "Disabling session.use_only_cookies INI setting is deprecated",
        ),
        deprecated(
            both(option_is("use_trans_sid"), e_binop(flag(), BinOp::StrictEq, e_int(1))),
            "Enabling session.use_trans_sid INI setting is deprecated",
        ),
        deprecated(
            both(option_is("referer_check"), e_not(is("value", e_str("")))),
            "Usage of session.referer_check INI setting is deprecated",
        ),
        deprecated(
            both(option_is("trans_sid_tags"), e_not(is("value", e_str("a=href,area=href,frame=src,form=")))),
            "Usage of session.trans_sid_tags INI setting is deprecated",
        ),
        deprecated(
            both(option_is("trans_sid_hosts"), e_not(is("value", e_str("")))),
            "Usage of session.trans_sid_hosts INI setting is deprecated",
        ),
    ];
    for (name, setter, conversion) in SETTERS {
        let store = bridge(setter, vec![conversion.of_value()]);
        let stored = match name {
            "sid_length" => when(
                e_binop(store, BinOp::StrictEq, e_int(0)),
                refuse(message("session.configuration \"session.sid_length\" must be between 22 and 256")),
            ),
            "sid_bits_per_character" => when(
                e_binop(store, BinOp::StrictEq, e_int(0)),
                refuse(message("session.configuration \"session.sid_bits_per_character\" must be between 4 and 6")),
            ),
            _ => s_expr(store),
        };
        body.push(when(option_is(name), vec![stored]));
    }
    body.push(when(option_is("use_trans_sid"), vec![s_expr(bridge("set_use_trans_sid", vec![flag()]))]));
    for name in COOKIE_SETTINGS {
        body.push(when(option_is(&format!("cookie_{name}")), vec![store_cookie_setting(name)]));
    }
    let boolean = SETTERS
        .iter()
        .filter(|(_, _, conversion)| matches!(conversion, Conversion::Bool))
        .map(|(name, _, _)| *name)
        .chain(["use_trans_sid", "cookie_secure", "cookie_partitioned", "cookie_httponly"])
        .map(option_is)
        .reduce(|left, right| e_binop(left, BinOp::Or, right));
    if let Some(boolean) = boolean {
        body.push(when(boolean, vec![s_expr(bridge("bool_text_set", vec![e_var("option"), e_var("value")]))]));
    }
    body.push(s_return(e_bool(true)));
    function("__elephc_session_ini_apply")
        .param("fn", TypeExpr::Str)
        .param("option", TypeExpr::Str)
        .param("value", TypeExpr::Str)
        .returns(TypeExpr::Bool)
        .body(body)
        .build()
}

/// Calls `__elephc_session_ini_apply()` for `function`.
fn apply(function: &str, option: Expr, value: Expr) -> Expr {
    e_call("__elephc_session_ini_apply", vec![e_str(function), option, value])
}

/// Refuses a NUL byte in `$arg`, which php takes as a path.
fn no_null_bytes(function: &str, arg: &str) -> Stmt {
    when(
        both(
            e_not(is(arg, e_null())),
            e_call("str_contains", vec![e_cast(CastType::String, e_var(arg)), e_str("\0")]),
        ),
        vec![s_throw(e_new(
            "ValueError",
            vec![e_str(&format!("{function}(): Argument #1 (${arg}) must not contain any null bytes"))],
        ))],
    )
}

/// Builds a function that reads directive `session.<name>` and changes it when `$arg` is given.
fn setting_function(function_name: &str, what: &str, arg: &str, ty: TypeExpr, name: &str, null_bytes: bool) -> Stmt {
    let mut body = Vec::new();
    if !null_bytes {
        body.push(no_null_bytes(function_name, arg));
    }
    body.extend(setting_guards(function_name, what, Some(arg), None));
    body.extend([
        s_assign("old", bridge(&format!("get_{name}"), vec![])),
        when(
            e_not(is(arg, e_null())),
            vec![s_expr(apply(
                function_name,
                e_str(&format!("session.{name}")),
                e_cast(CastType::String, e_var(arg)),
            ))],
        ),
        s_return(e_var("old")),
    ]);
    function(function_name)
        .param_default(arg, t_nullable(ty.clone()), e_null())
        .returns(t_union(vec![ty, TypeExpr::False]))
        .body(body)
        .build()
}

/// `session_name(?string $name = null): string|false`.
pub(super) fn decl_fn_session_name() -> Stmt {
    setting_function("session_name", "Session name", "name", TypeExpr::Str, "name", false)
}

/// `session_save_path(?string $path = null): string|false`.
pub(super) fn decl_fn_session_save_path() -> Stmt {
    setting_function("session_save_path", "Session save path", "path", TypeExpr::Str, "save_path", false)
}

/// `session_cache_limiter(?string $value = null): string|false`.
pub(super) fn decl_fn_session_cache_limiter() -> Stmt {
    setting_function("session_cache_limiter", "Session cache limiter", "value", TypeExpr::Str, "cache_limiter", true)
}

/// `session_cache_expire(?int $value = null): int|false`.
pub(super) fn decl_fn_session_cache_expire() -> Stmt {
    setting_function("session_cache_expire", "Session cache expiration", "value", TypeExpr::Int, "cache_expire", true)
}

/// `session_module_name(?string $module = null): string|false`.
pub(super) fn decl_fn_session_module_name() -> Stmt {
    let mut body = setting_guards("session_module_name", "Session save handler module", Some("module"), None);
    body.extend([
        s_assign(
            "old",
            e_ternary(
                e_binop(e_static_prop("__ElephcSessionState", "handler"), BinOp::StrictNotEq, e_null()),
                e_str("user"),
                e_str("files"),
            ),
        ),
        when(is("module", e_null()), vec![s_return(e_var("old"))]),
        s_assign("requested", e_cast(CastType::String, e_var("module"))),
        s_assign("lower", e_call("strtolower", vec![e_var("requested")])),
        when(
            is("lower", e_str("user")),
            vec![s_throw(e_new(
                "ValueError",
                vec![e_str("session_module_name(): Argument #1 ($module) cannot be \"user\"")],
            ))],
        ),
        when(
            e_not(is("lower", e_str("files"))),
            refuse(concat(vec![
                e_str("session_module_name(): Session handler module \""),
                e_var("requested"),
                e_str("\" cannot be found"),
            ])),
        ),
        s_expr(apply("session_module_name", e_str("session.save_handler"), e_var("requested"))),
        s_return(e_var("old")),
    ]);
    function("session_module_name")
        .param_default("module", t_nullable(TypeExpr::Str), e_null())
        .returns(t_union(vec![TypeExpr::Str, TypeExpr::False]))
        .body(body)
        .build()
}

/// Reads the options array of `session_set_cookie_params()` into `$new` and counts the known keys.
fn read_cookie_options() -> Vec<Stmt> {
    let name = "session_set_cookie_params";
    let mut body: Vec<Stmt> = [("path", 2), ("domain", 3), ("secure", 4), ("httponly", 5)]
        .into_iter()
        .map(|(arg, position)| {
            when(
                e_not(is(arg, e_null())),
                vec![s_throw(e_new(
                    "ValueError",
                    vec![e_str(&format!(
                        "{name}(): Argument #{position} (${arg}) must be null when argument #1 ($lifetime_or_options) is an array"
                    ))],
                ))],
            )
        })
        .collect();
    let mut each = vec![
        when(
            e_call("is_int", vec![e_var("key")]),
            vec![
                raise(
                    e_str(&format!("{name}(): Argument #1 ($lifetime_or_options) cannot contain numeric keys")),
                    "E_WARNING",
                ),
                s_continue(1),
            ],
        ),
        s_assign("lower", e_call("strtolower", vec![e_cast(CastType::String, e_var("key"))])),
    ];
    for setting in COOKIE_SETTINGS {
        let known = match setting {
            "partitioned" => both(is("lower", e_str(setting)), since(80500)),
            _ => is("lower", e_str(setting)),
        };
        let value = match setting {
            "secure" | "partitioned" | "httponly" => e_ternary(e_var("option"), e_str("1"), e_str("0")),
            _ => e_cast(CastType::String, e_var("option")),
        };
        each.push(when(
            known,
            vec![s_assign(&format!("new_{setting}"), value), s_expr(e_post_inc("found")), s_continue(1)],
        ));
    }
    each.push(raise(
        concat(vec![
            e_str(&format!("{name}(): Argument #1 ($lifetime_or_options) contains an unrecognized key \"")),
            e_cast(CastType::String, e_var("key")),
            e_str("\""),
        ]),
        "E_WARNING",
    ));
    body.extend([
        s_assign("found", e_int(0)),
        s_foreach(e_var("lifetime_or_options"), Some("key"), "option", each),
        when(
            is("found", e_int(0)),
            vec![s_throw(e_new(
                "ValueError",
                vec![e_str(&format!("{name}(): Argument #1 ($lifetime_or_options) must contain at least 1 valid key"))],
            ))],
        ),
    ]);
    body
}

/// `session_set_cookie_params(array|int $lifetime_or_options, ?string $path, ?string $domain,
/// ?bool $secure, ?bool $httponly): bool`.
pub(super) fn decl_fn_session_set_cookie_params() -> Stmt {
    let name = "session_set_cookie_params";
    let mut body = vec![when(
        e_binop(bridge("get_use_cookies", vec![]), BinOp::StrictEq, e_int(0)),
        refuse(e_str(&format!(
            "{name}(): Session cookies cannot be used when session.use_cookies is disabled"
        ))),
    )];
    body.extend(setting_guards(name, "Session cookie parameters", None, None));
    for setting in COOKIE_SETTINGS {
        body.push(s_assign(&format!("new_{setting}"), e_null()));
    }
    let mut positional =
        vec![s_assign("new_lifetime", e_cast(CastType::String, e_cast(CastType::Int, e_var("lifetime_or_options"))))];
    for (arg, value) in [
        ("path", e_cast(CastType::String, e_var("path"))),
        ("domain", e_cast(CastType::String, e_var("domain"))),
        ("secure", e_ternary(e_var("secure"), e_str("1"), e_str("0"))),
        ("httponly", e_ternary(e_var("httponly"), e_str("1"), e_str("0"))),
    ] {
        positional.push(when(e_not(is(arg, e_null())), vec![s_assign(&format!("new_{arg}"), value)]));
    }
    body.push(s_if(
        e_call("is_array", vec![e_var("lifetime_or_options")]),
        read_cookie_options(),
        vec![],
        Some(positional),
    ));
    for setting in COOKIE_SETTINGS {
        let new = format!("new_{setting}");
        body.push(when(
            both(
                e_not(is(&new, e_null())),
                e_not(apply(
                    name,
                    e_str(&format!("session.cookie_{setting}")),
                    e_cast(CastType::String, e_var(&new)),
                )),
            ),
            vec![s_return(e_bool(false))],
        ));
    }
    body.push(s_return(e_bool(true)));
    function(name)
        .param("lifetime_or_options", t_union(vec![t_array(), TypeExpr::Int]))
        .param_default("path", t_nullable(TypeExpr::Str), e_null())
        .param_default("domain", t_nullable(TypeExpr::Str), e_null())
        .param_default("secure", t_nullable(TypeExpr::Bool), e_null())
        .param_default("httponly", t_nullable(TypeExpr::Bool), e_null())
        .returns(TypeExpr::Bool)
        .body(body)
        .build()
}

/// The loop of `session_start()` that applies each option as an ini change.
fn apply_start_options() -> Stmt {
    let option_error = |rest: Vec<Expr>| {
        let mut parts = vec![e_str("session_start(): Option \""), e_var("key")];
        parts.extend(rest);
        s_throw(e_new("TypeError", vec![concat(parts)]))
    };
    let scalar = ["is_string", "is_int", "is_bool"]
        .into_iter()
        .map(|test| e_call(test, vec![e_var("option")]))
        .reduce(|left, right| e_binop(left, BinOp::Or, right))
        .unwrap_or_else(|| e_bool(true));
    let read_and_close = vec![
        when(
            both(
                both(since(80500), e_call("is_string", vec![e_var("option")])),
                e_not(both(
                    e_call("is_numeric", vec![e_var("option")]),
                    e_binop(
                        e_call("strpbrk", vec![e_cast(CastType::String, e_var("option")), e_str(".eE")]),
                        BinOp::StrictEq,
                        e_bool(false),
                    ),
                )),
            ),
            vec![option_error(vec![
                e_str("\" value must be of type compatible with int, \""),
                e_cast(CastType::String, e_var("option")),
                e_str("\" given"),
            ])],
        ),
        s_assign(
            "read_and_close",
            e_ternary(
                e_binop(e_cast(CastType::Int, e_var("option")), BinOp::Gt, e_int(0)),
                e_int(1),
                e_int(0),
            ),
        ),
        s_continue(1),
    ];
    s_foreach(
        e_var("options"),
        Some("key"),
        "option",
        vec![
            when(
                e_call("is_int", vec![e_var("key")]),
                vec![
                    when(
                        since(80500),
                        vec![s_throw(e_new(
                            "ValueError",
                            vec![e_str(
                                "session_start(): Argument #1 ($options) must be of type array with keys as string",
                            )],
                        ))],
                    ),
                    s_continue(1),
                ],
            ),
            when(
                e_not(scalar),
                vec![option_error(vec![
                    e_str("\" must be of type string|int|bool, "),
                    e_call("get_debug_type", vec![e_var("option")]),
                    e_str(" given"),
                ])],
            ),
            when(is("key", e_str("read_and_close")), read_and_close),
            when(
                e_not(apply(
                    "session_start",
                    e_binop(e_str("session."), BinOp::Concat, e_var("key")),
                    e_cast(CastType::String, e_var("option")),
                )),
                vec![raise(
                    concat(vec![e_str("session_start(): Setting option \""), e_var("key"), e_str("\" failed")]),
                    "E_WARNING",
                )],
            ),
        ],
    )
}

/// `session_start(array $options = []): bool`.
pub(super) fn decl_fn_session_start() -> Stmt {
    function("session_start")
        .param_default("options", t_mixed(), e_array(vec![]))
        .returns(TypeExpr::Bool)
        .body(vec![
            when(
                e_not(e_call("is_array", vec![e_var("options")])),
                vec![s_throw(e_new(
                    "TypeError",
                    vec![concat(vec![
                        e_str("session_start(): Argument #1 ($options) must be of type array, "),
                        e_call("get_debug_type", vec![e_var("options")]),
                        e_str(" given"),
                    ])],
                ))],
            ),
            when(
                session_active(),
                vec![
                    raise(
                        started_from(
                            e_str("session_start(): Ignoring session_start() because a session is already active"),
                            true,
                        ),
                        "E_NOTICE",
                    ),
                    s_return(e_bool(true)),
                ],
            ),
            when(
                both(
                    e_binop(bridge("get_use_cookies", vec![]), BinOp::StrictEq, e_int(1)),
                    e_call("__elephc_headers_sent", vec![]),
                ),
                refuse(sent_from(e_str("session_start(): Session cannot be started"))),
            ),
            s_assign("read_and_close", e_int(0)),
            apply_start_options(),
            s_return(e_call("__elephc_session_start_core", vec![e_var("read_and_close")])),
        ])
        .build()
}

/// `__elephc_web_trigger_error($message, $level)`: raises a session diagnostic as php does.
///
/// It reaches the display, the user error handler and `error_get_last()`, and `@` and
/// `error_reporting()` silence it.
pub(super) fn decl_fn_trigger_error() -> Stmt {
    let raise_as = |builtin: &str| vec![s_expr(e_call(builtin, vec![e_var("message")]))];
    function("__elephc_web_trigger_error")
        .param("message", TypeExpr::Str)
        .param_default("error_level", TypeExpr::Int, e_const("E_NOTICE"))
        .returns(TypeExpr::Void)
        .body(vec![s_if(
            is("error_level", e_const("E_WARNING")),
            raise_as("__elephc_builtin_warning"),
            vec![(is("error_level", e_const("E_DEPRECATED")), raise_as("__elephc_builtin_deprecated"))],
            Some(raise_as("__elephc_builtin_notice")),
        )])
        .build()
}
