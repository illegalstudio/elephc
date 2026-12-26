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
//! - A strict wrapper throws PHP's `TypeError` for any other type before the line is sent.

use crate::parser::ast::{BinOp, Expr, Stmt, TypeExpr};
use crate::synthetic_class::{
    e_binop, e_bool, e_call, e_concat_all, e_int, e_new_fq, e_not, e_null, e_str, e_ternary,
    e_var, function, s_assign, s_expr, s_if, s_return, s_throw, t_array, t_int, t_mixed, t_nullable,
    t_union, FunctionBuilder,
};
use crate::web_prelude::PhpVersion;

/// Public cookie functions and the strict wrapper that replaces each in strict files.
const WRAPPERS: &[(&str, &str, bool)] = &[
    ("setcookie", "__elephc_setcookie_strict", true),
    ("setrawcookie", "__elephc_setrawcookie_strict", false),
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
        .find_map(|(public, wrapper, _)| (*public == key).then_some(*wrapper))
}

/// Returns the strict wrapper of one public cookie function, with its URL-encoding choice.
pub(super) fn wrapper_of(public: &str) -> Option<(&'static str, bool)> {
    WRAPPERS
        .iter()
        .find_map(|(name, wrapper, encode)| (*name == public).then_some((*wrapper, *encode)))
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
    let mut body = Vec::new();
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
    }
    body.push(s_return(send(name, url_encode)));
    declaration.returns(TypeExpr::Bool).body(body).build()
}

/// Declares the strict_types entry point of the public function `name`.
pub(super) fn strict_decl(wrapper: &str, name: &str, url_encode: bool) -> Stmt {
    let mut declaration = function(wrapper);
    let mut body = Vec::new();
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
