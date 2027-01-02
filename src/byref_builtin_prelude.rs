//! Purpose:
//! Declares a PHP function for each builtin with a by-reference parameter that a program may
//! call by name at run time, such as `$f = 'sort'; $f($a);`.
//!
//! Called from:
//! - `crate::pipeline::compile()`, the codegen test harness, and the error-test harness.
//! - `crate::codegen::lower_inst::callables`, which lists each declaration under the builtin's
//!   public name in the runtime string dispatch.
//!
//! Key details:
//! - Runtime name dispatch calls through a callable descriptor. A declaration with PHP
//!   parameters gives it the by-reference ABI that the builtin's own lowering does not have, and
//!   every call inside the body is an ordinary static builtin call.
//! - A declaration is injected only when the program calls something dynamically and names the
//!   builtin in a string literal, so a name assembled at run time is not found. A literal inside
//!   the source of an `eval` does not count: the interpreter performs that call itself, and a
//!   declaration would link the builtin's library into the program.
//! - A call whose name is known at compile time keeps the builtin's own lowering, except for
//!   the builtins [`replaces_static_call`] lists.

use crate::parser::ast::{BinOp, CastType, Expr, ExprKind, Program, Stmt, StmtKind, TypeExpr};
use elephc_builtin_contract::{lookup, DefaultSpec, ParamSpec, TypeSpec};

use crate::synthetic_class::{
    e_array, e_binop, e_bool, e_call, e_cast, e_closure_call, e_int, e_match, e_new_fq, e_null,
    e_null_coalesce, e_spread,
    e_str, e_ternary, e_var, function, s_assign, s_expr, s_foreach, s_if, s_return, t_array, t_class, t_mixed, t_nullable,
    FunctionBuilder,
};

/// The prefix of the declaration that stands for a builtin in runtime name dispatch.
const PREFIX: &str = "__elephc_byref_";

/// The recursion behind `array_walk_recursive()`.
const WALK_STEP: &str = "__elephc_walk_step";

/// Returns the name of the declaration that stands for the builtin `name`.
pub(crate) fn wrapper_name(name: &str) -> String {
    format!("{PREFIX}{}", name.to_ascii_lowercase())
}

/// Returns true when a call that names `name` in a literal must go through the declaration,
/// because the builtin's own lowering rejects the caller's variable there.
///
/// Every other builtin keeps its own lowering, which also binds a property receiver live.
pub(crate) fn replaces_static_call(name: &str) -> bool {
    const REPLACED: &[&str] = &[
        "arsort", "array_multisort", "asort", "end", "natcasesort", "natsort", "next", "prev",
        "reset", "settype", "shuffle", "uasort", "uksort", "usort",
    ];
    REPLACED.iter().any(|replaced| name.eq_ignore_ascii_case(replaced))
}

/// Returns the builtin that the declaration `name` stands for.
pub(crate) fn public_name(name: &str) -> Option<&str> {
    name.trim_start_matches('\\').strip_prefix(PREFIX)
}

/// The builtins declared here. Their parameter names, references and defaults come from the
/// shared builtin contract.
const BUILTINS: &[&str] = &[
    "sort", "rsort", "asort", "arsort", "ksort", "krsort", "natsort", "natcasesort", "shuffle",
    "array_pop", "array_shift", "end", "reset", "next", "prev", "usort", "uasort", "uksort",
    "array_walk", "array_walk_recursive", "array_push", "array_unshift", "preg_match",
    "preg_match_all", "mb_ereg", "mb_eregi", "fsockopen", "pfsockopen", "array_splice",
    "array_multisort", "settype", "similar_text", "getopt", "flock", "stream_select",
    "stream_socket_accept", "stream_socket_recvfrom", "stream_socket_server", "proc_open",
    "openssl_encrypt", "xml_parse_into_struct", "mb_parse_str", "pcntl_wait", "pcntl_waitpid",
    "pcntl_waitid", "pcntl_sigprocmask", "pcntl_sigwaitinfo", "pcntl_sigtimedwait",
];

/// Returns the type the declaration of `name` gives `param`.
///
/// The contract describes what the builtin accepts. A declaration needs a narrower type where
/// the builtin's lowering reads a concrete runtime shape from the forwarded value.
fn declared_type(name: &str, param: &ParamSpec) -> Option<TypeExpr> {
    match (name, param.name) {
        (_, "array" | "array1") | ("array_multisort", "array2") => Some(t_array()),
        ("stream_select", "read" | "write" | "except") => Some(t_nullable(t_array())),
        ("stream_select", "seconds" | "microseconds") => Some(t_nullable(TypeExpr::Int)),
        (_, "callback") => Some(t_class("callable")),
        (_, "timeout") => Some(t_nullable(TypeExpr::Float)),
        ("xml_parse_into_struct", "parser") => Some(t_class("XMLParser")),
        ("getopt", "long_options") | ("proc_open", "descriptor_spec") | (_, "signals") => {
            Some(t_mixed())
        }
        _ => {
            // By-reference storage keeps the caller's own type.
            if param.by_ref && !matches!(param.default, Some(DefaultSpec::Str(_))) {
                return None;
            }
            let scalar = match param.ty {
                TypeSpec::Int => TypeExpr::Int,
                TypeSpec::Str => TypeExpr::Str,
                _ => return None,
            };
            Some(match param.default {
                Some(DefaultSpec::Null) => t_nullable(scalar),
                _ => scalar,
            })
        }
    }
}

/// Returns the default the declaration of `name` gives `param`.
fn declared_default(name: &str, param: &ParamSpec) -> Option<Expr> {
    match (name, param.name) {
        // PHP's defaults for parameters the contract lists as required.
        ("fsockopen" | "pfsockopen", "port") => return Some(e_int(-1)),
        ("array_multisort", "array2") => return Some(e_array(Vec::new())),
        _ => {}
    }
    param.default.map(|default| match default {
        DefaultSpec::Null => e_null(),
        DefaultSpec::Int(value) => e_int(value),
        DefaultSpec::Bool(value) => e_bool(value),
        DefaultSpec::Str(value) => e_str(value),
        DefaultSpec::EmptyArray => e_array(Vec::new()),
        other => unreachable!("{name}() has no declaration for the default {other:?}"),
    })
}

/// The types `settype()` accepts, which its lowering needs written out.
const SETTYPE_TYPES: &[&str] = &[
    "int", "integer", "bool", "boolean", "float", "double", "string", "array", "object", "null",
];

/// Builds the declaration that forwards every parameter to the builtin `name`.
fn declaration(name: &str) -> Stmt {
    let contract = lookup(name).expect("every by-name builtin has a contract");
    let mut builder: FunctionBuilder = function(&format!("{PREFIX}{name}"));
    let mut arguments = Vec::new();
    for param in contract.params {
        arguments.push(e_var(param.name));
        let ty = declared_type(name, param);
        builder = match (param.by_ref, declared_default(name, param)) {
            (true, Some(default)) => builder.param_by_ref_default(param.name, ty, default),
            (true, None) => builder.param_by_ref(param.name, ty),
            (false, Some(default)) => match ty {
                Some(ty) => builder.param_default(param.name, ty, default),
                None => builder.param_untyped_default(param.name, default),
            },
            (false, None) => match ty {
                Some(ty) => builder.param(param.name, ty),
                None => builder.param_untyped(param.name),
            },
        };
    }
    // PHP forwards `array_walk()`'s `$arg` only when it is given.
    let variadic = match name {
        "array_walk" | "array_walk_recursive" => Some("arg"),
        _ => contract.variadic,
    };
    if let Some(variadic) = variadic {
        arguments.push(e_spread(e_var(variadic)));
        builder = builder.variadic(variadic, Some(t_mixed()));
    }
    builder.body(body(name, arguments)).build()
}

/// Returns the body of the declaration for `name`, whose parameters are `arguments`.
fn body(name: &str, arguments: Vec<Expr>) -> Vec<Stmt> {
    match name {
        // `array_unshift()` cannot take its values through an unpacking, and splicing them at
        // offset 0 renumbers the integer keys and keeps the string keys the same way.
        "array_unshift" => vec![
            s_expr(e_call(
                "array_splice",
                vec![e_var("array"), e_int(0), e_int(0), e_var("values")],
            )),
            s_return(e_call("count", vec![e_var("array")])),
        ],
        // PHP orders these as `asort()` does under `SORT_NATURAL` (6), with `SORT_FLAG_CASE`
        // (8) for `natcasesort()`; their own lowering takes only integer lists.
        "natsort" | "natcasesort" => vec![s_return(e_call(
            "asort",
            vec![e_var("array"), e_int(if name == "natsort" { 6 } else { 14 })],
        ))],
        "array_walk" => walk_body(None),
        // The recursion cannot unpack `$arg` beside a by-reference element, so it goes through
        // a second declaration that receives the collected array.
        "array_walk_recursive" => vec![s_return(e_call(
            WALK_STEP,
            vec![e_var("array"), e_var("callback"), e_var("arg")],
        ))],
        "array_multisort" => vec![
            s_if(
                e_binop(e_call("func_num_args", vec![]), BinOp::Lt, e_int(2)),
                vec![s_return(e_call("sort", vec![e_var("array1")]))],
                vec![],
                None,
            ),
            s_return(e_call(name, arguments)),
        ],
        // `mb_parse_str()` writes only into a local of its own, not through a reference.
        "mb_parse_str" => vec![
            s_assign("parsed", e_array(Vec::new())),
            s_assign("ok", e_call(name, vec![e_var("string"), e_var("parsed")])),
            s_assign("result", e_var("parsed")),
            s_return(e_var("ok")),
        ],
        // `flock()` writes `$would_block` only into a local of its own.
        "flock" => vec![
            s_assign("blocked", e_int(0)),
            s_assign(
                "ok",
                e_call(name, vec![e_var("stream"), e_var("operation"), e_var("blocked")]),
            ),
            s_assign("would_block", e_var("blocked")),
            s_return(e_var("ok")),
        ],
        // The signal lowerings take integer lists, and write only into locals of their own.
        "pcntl_sigprocmask" => vec![
            s_assign("set", signal_list()),
            s_assign("previous", e_array(Vec::new())),
            s_assign(
                "ok",
                e_call(name, vec![e_var("mode"), e_var("set"), e_var("previous")]),
            ),
            s_assign("old_signals", e_var("previous")),
            s_return(e_var("ok")),
        ],
        "pcntl_sigwaitinfo" | "pcntl_sigtimedwait" => {
            let mut call = vec![e_var("set"), e_var("details")];
            call.extend(arguments.into_iter().skip(2));
            vec![
                s_assign("set", signal_list()),
                s_assign("details", e_array(Vec::new())),
                s_assign("signal", e_call(name, call)),
                s_assign("info", e_var("details")),
                s_return(e_var("signal")),
            ]
        }
        // The runtime reads plain integers; a null `$seconds` waits for about three years,
        // which stays inside the range every target's `select()` accepts.
        "stream_select" => vec![
            s_assign("wait", e_cast(CastType::Int, e_null_coalesce(e_var("seconds"), e_int(100_000_000)))),
            s_assign("extra", e_cast(CastType::Int, e_null_coalesce(e_var("microseconds"), e_int(0)))),
            s_return(e_call(
                name,
                vec![e_var("read"), e_var("write"), e_var("except"), e_var("wait"), e_var("extra")],
            )),
        ],
        // The sender address is written into a local of its own.
        "stream_socket_recvfrom" => vec![
            s_assign("peer", e_str("")),
            s_assign(
                "data",
                e_call(name, vec![e_var("socket"), e_var("length"), e_var("flags"), e_var("peer")]),
            ),
            s_assign("address", e_var("peer")),
            s_return(e_var("data")),
        ],
        // The timeout lowerings take a float; PHP's null is `default_socket_timeout`.
        "stream_socket_accept" => vec![
            s_assign("wait", timeout_seconds()),
            s_assign("peer", e_str("")),
            s_assign(
                "connection",
                e_call(name, vec![e_var("socket"), e_var("wait"), e_var("peer")]),
            ),
            s_assign("peer_name", e_var("peer")),
            s_return(e_var("connection")),
        ],
        "fsockopen" | "pfsockopen" => vec![s_return(e_call(
            name,
            vec![
                e_var("hostname"),
                e_var("port"),
                e_var("error_code"),
                e_var("error_message"),
                timeout_seconds(),
            ],
        ))],
        "settype" => vec![s_return(e_match(
            e_call("strtolower", vec![e_var("type")]),
            SETTYPE_TYPES
                .iter()
                .map(|ty| (vec![e_str(ty)], e_call(name, vec![e_var("var"), e_str(ty)])))
                .collect(),
            Some(e_throw(e_new_fq(
                "ValueError",
                vec![e_str("settype(): Argument #2 ($type) must be a valid type")],
            ))),
        ))],
        _ => vec![s_return(e_call(name, arguments))],
    }
}

/// Returns `$signals` as the integer list the signal builtins take.
fn signal_list() -> Expr {
    e_call("array_values", vec![e_call("array_map", vec![e_str("intval"), e_var("signals")])])
}

/// Returns `$timeout` as a float, with PHP's stock `default_socket_timeout` for null.
fn timeout_seconds() -> Expr {
    e_cast(CastType::Float, e_null_coalesce(e_var("timeout"), e_int(60)))
}

/// Returns the body of `array_walk()`, which passes each element to the callback by reference.
///
/// `step` names the recursion that visits nested arrays for `array_walk_recursive()`, whose
/// `$arg` is already an array.
fn walk_body(step: Option<&str>) -> Vec<Stmt> {
    // `arg: 10` lands in the variadic under its own name, which the callback must not see.
    let extra = e_ternary(
        e_call("array_key_exists", vec![e_str("arg"), e_var("arg")]),
        e_call("array_values", vec![e_var("arg")]),
        e_var("arg"),
    );
    let call = s_expr(e_closure_call(
        "callback",
        vec![e_var("value"), e_var("key"), e_spread(extra)],
    ));
    let visit = match step {
        Some(step) => s_if(
            e_call("is_array", vec![e_var("value")]),
            vec![s_expr(e_call(step, vec![e_var("value"), e_var("callback"), e_var("arg")]))],
            vec![],
            Some(vec![call]),
        ),
        None => call,
    };
    vec![
        s_foreach_by_ref(e_var("array"), Some("key"), "value", vec![visit]),
        s_return(e_bool(true)),
    ]
}

/// Builds the recursion `array_walk_recursive()` uses for nested arrays.
fn walk_step_declaration() -> Stmt {
    function(WALK_STEP)
        .param_by_ref("array", Some(t_array()))
        .param("callback", t_class("callable"))
        .param("arg", t_array())
        .body(walk_body(Some(WALK_STEP)))
        .build()
}

/// Wraps `value` in a `throw` expression.
fn e_throw(value: Expr) -> Expr {
    Expr::new(ExprKind::Throw(Box::new(value)), crate::span::Span::dummy())
}

/// Builds a `foreach` whose value variable binds each element by reference.
fn s_foreach_by_ref(array: Expr, key: Option<&str>, value: &str, body: Vec<Stmt>) -> Stmt {
    let mut statement = s_foreach(array, key, value, body);
    if let StmtKind::Foreach { value_by_ref, .. } = &mut statement.kind {
        *value_by_ref = true;
    }
    statement
}

/// Prepends the declarations of the by-reference builtins the program may call by name.
pub fn inject_if_used(
    program: Program,
    inventory: &mut crate::optimize::reachability::PreludeInventory,
) -> Program {
    let usage = crate::prelude_prune::usage::collect(&program);
    // `call_user_func_array('sort', [&$a])` names its callee by a literal alone.
    let forwards_call = ["call_user_func", "call_user_func_array"]
        .iter()
        .any(|name| usage.functions.contains(*name));
    if !usage.dynamic_function_call && !forwards_call {
        return program;
    }
    let mut declarations = Vec::new();
    for &name in BUILTINS {
        if usage.host_literals.contains(name) {
            let declaration = vec![declaration(name)];
            inventory.record_program("byref_builtin", &declaration);
            // Only the runtime dispatch reaches it, so no AST reference keeps it.
            inventory.record_required_function("byref_builtin", &format!("{PREFIX}{name}"));
            declarations.extend(declaration);
            if name == "array_walk_recursive" {
                let step = vec![walk_step_declaration()];
                inventory.record_program("byref_builtin", &step);
                declarations.extend(step);
            }
        }
    }
    if declarations.is_empty() {
        return program;
    }
    declarations.extend(program);
    declarations
}
