//! Purpose:
//! Binds the arguments of `setcookie()` and `setrawcookie()` the way PHP binds those of an
//! internal function, which the user-function rules of a prelude declaration do not.
//!
//! Called from:
//! - `crate::response_prelude::response_declarations`.
//! - `crate::ir_lower::expr::function_calls` when the caller's file declared strict_types.
//!
//! Key details:
//! - In coercive mode `null` becomes the parameter's default with PHP 8.1's deprecation.
//! - A first-class callable goes through an entry point that reads the invoking file's mode.
//! - A strict wrapper throws PHP's `TypeError` for any other type before the line is sent.

use crate::parser::ast::{BinOp, CastType, Expr, Stmt, TypeExpr};
use crate::synthetic_class::{
    e_binop, e_bool, e_call, e_cast, e_concat, e_concat_all, e_float, e_int, e_new_fq, e_not, e_null, e_spread, e_str, e_ternary,
    e_var, function, s_assign, s_expr, s_if, s_return, s_throw, t_array, t_int, t_mixed, t_nullable,
    t_union, FunctionBuilder,
};
use super::refuse_extra_arguments;
use crate::web_prelude::PhpVersion;

/// Public functions that bind `null` as an internal function does, the strict wrapper that
/// replaces each in strict files, and the entry point of their first-class callables, which
/// picks a mode at each call.
const WRAPPERS: &[(&str, &str, &str, bool)] = &[
    ("setcookie", "__elephc_setcookie_strict", "__elephc_setcookie_callable", true),
    ("setrawcookie", "__elephc_setrawcookie_strict", "__elephc_setrawcookie_callable", false),
    ("ob_gzhandler", "__elephc_ob_gzhandler_strict", "__elephc_ob_gzhandler_callable", false),
];

/// One cookie parameter: its name, PHP's type name, and the value `null` turns into.
struct Parameter {
    name: &'static str,
    php_type: &'static str,
    default: fn() -> Expr,
}

/// The empty string, the default of every string parameter.
fn empty_string() -> Expr {
    e_str("")
}

/// Zero, the default expiry.
fn zero() -> Expr {
    e_int(0)
}

/// False, the default of both flags.
fn off() -> Expr {
    e_bool(false)
}

/// The parameters in PHP's order.
const PARAMETERS: [Parameter; 7] = [
    Parameter { name: "name", php_type: "string", default: empty_string },
    Parameter { name: "value", php_type: "string", default: empty_string },
    Parameter { name: "expires_or_options", php_type: "array|int", default: zero },
    Parameter { name: "path", php_type: "string", default: empty_string },
    Parameter { name: "domain", php_type: "string", default: empty_string },
    Parameter { name: "secure", php_type: "bool", default: off },
    Parameter { name: "httponly", php_type: "bool", default: off },
];

/// Returns the strict wrapper for one canonical cookie function name.
pub(crate) fn wrapper_name(name: &str) -> Option<&'static str> {
    let key = crate::names::php_symbol_key(name.trim_start_matches('\\'));
    WRAPPERS
        .iter()
        .find_map(|(public, wrapper, ..)| (*public == key).then_some(*wrapper))
}

/// Returns the first-class callable entry point for one canonical cookie function name.
pub(crate) fn callable_name(name: &str) -> Option<&'static str> {
    let key = crate::names::php_symbol_key(name.trim_start_matches('\\'));
    WRAPPERS
        .iter()
        .find_map(|(public, _, callable, _)| (*public == key).then_some(*callable))
}

/// Returns the strict wrapper of one public cookie function, with its URL-encoding choice.
pub(super) fn wrapper_of(public: &str) -> Option<(&'static str, bool)> {
    WRAPPERS
        .iter()
        .find_map(|(name, wrapper, _, encode)| (*name == public).then_some((*wrapper, *encode)))
}

/// Declares the entry point of a first-class `name(...)` callable. PHP takes `strict_types` from
/// the file that invokes a callable, not from the one that created it, so this reads the mode
/// each invocation publishes and forwards to the matching function.
pub(super) fn callable_decl(callable: &str, wrapper: &str, name: &str, returns: TypeExpr) -> Stmt {
    let forward = |target: &str| s_return(e_call(target, vec![e_spread(e_var("arguments"))]));
    function(callable)
        .variadic("arguments", Some(t_mixed()))
        .body(vec![
            s_if(e_call("__elephc_call_strict_types", vec![]), vec![forward(wrapper)], vec![], None),
            forward(name),
        ])
        .returns(returns)
        .build()
}

/// Builds the call of the shared implementation for the public function `name`.
fn send(name: &str, url_encode: bool) -> Expr {
    let mut arguments = vec![
        e_str(name),
        e_bool(url_encode),
        e_call("func_num_args", vec![]),
    ];
    arguments.extend(PARAMETERS.map(|parameter| e_var(parameter.name)));
    e_call("__elephc_send_cookie", arguments)
}

/// Declares one PHP-visible cookie function with PHP's coercive handling of `null`.
pub(super) fn weak_decl(
    mut declaration: FunctionBuilder,
    name: &str,
    url_encode: bool,
    php_version: PhpVersion,
) -> Stmt {
    let mut body = vec![refuse_extra_arguments(name, "at most", 7)];
    for (index, parameter) in PARAMETERS.iter().enumerate() {
        let declared = match parameter.php_type {
            "string" => t_nullable(TypeExpr::Str),
            "bool" => t_nullable(TypeExpr::Bool),
            _ => t_union(vec![t_array(), t_int(), TypeExpr::Void]),
        };
        declaration = if index == 0 {
            declaration.param(parameter.name, declared)
        } else {
            declaration.param_default(parameter.name, declared, (parameter.default)())
        };
        let mut fallback = Vec::new();
        if php_version >= PhpVersion::Php81 {
            let message = format!(
                "{name}(): Passing null to parameter #{} (${}) of type {} is deprecated",
                index + 1,
                parameter.name,
                parameter.php_type,
            );
            fallback.push(s_expr(e_call("__elephc_builtin_deprecated", vec![e_str(&message)])));
        }
        fallback.push(s_assign(parameter.name, (parameter.default)()));
        body.push(s_if(
            e_binop(e_var(parameter.name), BinOp::StrictEq, e_null()),
            fallback,
            vec![],
            None,
        ));
        if parameter.php_type == "array|int" {
            body.extend(coerce_expiry(name, index, parameter, php_version));
        }
    }
    body.push(s_return(send(name, url_encode)));
    declaration.returns(TypeExpr::Bool).body(body).build()
}

/// Binds a runtime value to the `array|int` parameter as PHP's coercive mode does: an array or
/// integer passes, a value no integer can stand for throws `TypeError`, and a lost fraction is
/// deprecated. Compiled calls do not check a union parameter themselves.
fn coerce_expiry(
    name: &str,
    index: usize,
    parameter: &Parameter,
    php_version: PhpVersion,
) -> Vec<Stmt> {
    let value = || e_var(parameter.name);
    let is = |predicate: &str| e_call(predicate, vec![value()]);
    let number = || e_cast(CastType::Float, value());
    let refuse = || {
        let message = format!(
            "{name}(): Argument #{} (${}) must be of type {}, ",
            index + 1,
            parameter.name,
            parameter.php_type,
        );
        let given = e_ternary(is("is_resource"), e_str("resource"), e_call("get_debug_type", vec![value()]));
        s_throw(e_new_fq("TypeError", vec![e_concat_all(vec![e_str(&message), given, e_str(" given")])]))
    };
    let unbindable = e_binop(
        e_binop(is("is_object"), BinOp::Or, is("is_resource")),
        BinOp::Or,
        e_binop(is("is_string"), BinOp::And, e_not(is("is_numeric"))),
    );
    // A string that spells the integer it converts to needs no check, and near `PHP_INT_MAX`
    // the float comparison below would round it out of range.
    let spelled = e_call("ltrim", vec![e_call("trim", vec![value()]), e_str("+0")]);
    let inexact_string = e_binop(
        is("is_string"),
        BinOp::And,
        e_binop(e_cast(CastType::String, e_cast(CastType::Int, value())), BinOp::StrictNotEq, spelled),
    );
    let fractional = e_binop(is("is_float"), BinOp::Or, inexact_string);
    // The range is `[-2^63, 2^63)`; NaN and the infinities fail it with the values no integer holds.
    let bound = 9.223_372_036_854_775_808e18;
    let in_range = e_binop(
        e_binop(number(), BinOp::GtEq, e_float(-bound)),
        BinOp::And,
        e_binop(number(), BinOp::Lt, e_float(bound)),
    );
    let mut narrow = vec![s_if(e_not(in_range), vec![refuse()], vec![], None)];
    if php_version >= PhpVersion::Php81 {
        let lost = e_binop(number(), BinOp::StrictNotEq, e_call("floor", vec![number()]));
        let shown = e_ternary(
            is("is_string"),
            e_concat_all(vec![e_str("float-string \""), e_cast(CastType::String, value()), e_str("\"")]),
            e_concat(e_str("float "), e_cast(CastType::String, value())),
        );
        let message = e_concat_all(vec![e_str("Implicit conversion from "), shown, e_str(" to int loses precision")]);
        narrow.push(s_if(lost, vec![s_expr(e_call("__elephc_builtin_deprecated", vec![message]))], vec![], None));
    }
    vec![
        s_if(unbindable, vec![refuse()], vec![], None),
        s_if(fractional, narrow, vec![], None),
        s_if(
            e_not(is("is_array")),
            vec![s_assign(parameter.name, e_cast(CastType::Int, value()))],
            vec![],
            None,
        ),
    ]
}

/// Declares the strict_types entry point of the public function `name`.
pub(super) fn strict_decl(wrapper: &str, name: &str, url_encode: bool) -> Stmt {
    let mut declaration = function(wrapper);
    let mut body = vec![refuse_extra_arguments(name, "at most", 7)];
    for (index, parameter) in PARAMETERS.iter().enumerate() {
        declaration = if index == 0 {
            declaration.param(parameter.name, t_mixed())
        } else {
            declaration.param_default(parameter.name, t_mixed(), (parameter.default)())
        };
        let value = || e_var(parameter.name);
        let is = |predicate: &str| e_call(predicate, vec![value()]);
        let accepted = match parameter.php_type {
            "string" => is("is_string"),
            "bool" => is("is_bool"),
            _ => e_binop(is("is_int"), BinOp::Or, is("is_array")),
        };
        // PHP names a refused boolean by its value.
        let given = e_ternary(
            is("is_bool"),
            e_ternary(value(), e_str("true"), e_str("false")),
            e_call("get_debug_type", vec![value()]),
        );
        let message = format!(
            "{name}(): Argument #{} (${}) must be of type {}, ",
            index + 1,
            parameter.name,
            parameter.php_type,
        );
        body.push(s_if(
            e_not(accepted),
            vec![s_throw(e_new_fq(
                "TypeError",
                vec![e_concat_all(vec![e_str(&message), given, e_str(" given")])],
            ))],
            vec![],
            None,
        ));
    }
    body.push(s_return(send(name, url_encode)));
    declaration.returns(TypeExpr::Bool).body(body).build()
}
