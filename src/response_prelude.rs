//! Purpose:
//! Injects the response functions written as PHP declarations: `headers_sent()`, `setcookie()`,
//! `setrawcookie()`, `ob_gzhandler()` and `request_parse_body()`.
//!
//! Called from:
//! - `crate::pipeline::compile()`, before the web prelude and name resolution. The web prelude
//!   scans for the superglobals a program reads, and `ob_gzhandler()` reads `$_SERVER`.
//!
//! Key details:
//! - Pay-for-use per function, with the redeclaration guard and the autoload probe of
//!   `crate::version_prelude`. An `eval()` the interpreter has to run can name any of them, so it
//!   injects them: the interpreter calls these compiled declarations and holds no copy.
//!   `ob_gzhandler()` adds no library there, since a program with the interpreter links zlib for
//!   its phar and stream classes already.
//! - `--web` programs always carry the cookie functions, so a callable name built at run time
//!   finds them.
//! - Both cookie functions follow `php_setcookie_common()` and `php_setcookie()` of php-src's
//!   `ext/standard/head.c`: same checks, same order, same messages.

pub use crate::autoload::prelude_probe::AutoloadedFunctions;
use crate::parser::ast::{BinOp, CastType, Expr, Program, Stmt, TypeExpr};
use crate::synthetic_class::{
    e_binop, e_bool, e_call, e_cast, e_concat, e_concat_all, e_int, e_new_fq, e_not, e_null, e_str,
    e_ternary, e_var, function, internal_declarations, s_assign, s_else_if, s_expr, s_foreach,
    s_if, s_return, s_throw, t_mixed,
};
use crate::web_prelude::PhpVersion;

mod cookie_arguments;
mod gzip;
mod request_body;

pub(crate) use cookie_arguments::callable_name as callable_entry_name;
pub(crate) use cookie_arguments::wrapper_name as strict_wrapper_name;

/// Every function this prelude injects per name, which `crate::autoload::prelude_probe` also
/// looks for in the autoload closure.
pub(crate) const PROBED_FUNCTIONS: &[&str] = &[
    "headers_sent",
    "setcookie",
    "setrawcookie",
    "ob_gzhandler",
    REQUEST_PARSE_BODY,
];

/// The function PHP 8.4 added.
const REQUEST_PARSE_BODY: &str = "request_parse_body";

/// The cookie functions, which a `--web` program always carries.
const COOKIE_FUNCTIONS: &[&str] = &["setcookie", "setrawcookie"];

/// The characters php-src refuses in a raw value, a path and a domain; a name also refuses `=`.
const ILLEGAL_CHARACTERS: &str = ",; \t\r\n\x0b\x0c";

/// php-src's `ILLEGAL_COOKIE_CHARACTER` message tail.
const ILLEGAL_CHARACTERS_TEXT: &str =
    "\",\", \";\", \" \", \"\\t\", \"\\r\", \"\\n\", \"\\013\", or \"\\014\"";

/// The first timestamp of year 10000, which an expiry date cannot spell.
const FIRST_REFUSED_EXPIRY: i64 = 253_402_300_800;

/// Refuses more arguments than PHP's `maximum`, which a spread call can pass to a prelude
/// declaration, before the function does anything. `bound` is PHP's wording for that maximum.
pub(crate) fn refuse_extra_arguments(name: &str, bound: &str, maximum: i64) -> Stmt {
    let noun = if maximum == 1 { "argument" } else { "arguments" };
    let message = format!("{name}() expects {bound} {maximum} {noun}, ");
    let given = || e_call("func_num_args", vec![]);
    s_if(
        e_binop(given(), BinOp::Gt, e_int(maximum)),
        vec![s_throw(e_new_fq(
            "ArgumentCountError",
            vec![e_concat_all(vec![e_str(&message), given(), e_str(" given")])],
        ))],
        vec![],
        None,
    )
}

/// Declares `headers_sent()`, which reads the runtime's record of the first output.
///
/// php-src always writes both reference arguments: an empty file and line 0 while no output has
/// started. The untyped parameters keep the caller's variables unconstrained, as in its stub.
fn headers_sent_decl() -> Stmt {
    function("headers_sent")
        .param_by_ref_default("filename", None, e_null())
        .param_by_ref_default("line", None, e_null())
        .returns(TypeExpr::Bool)
        .body(vec![
            // Refused before the references are written.
            refuse_extra_arguments("headers_sent", "at most", 2),
            s_assign("filename", e_call("__elephc_output_start_file", vec![])),
            s_assign("line", e_call("__elephc_output_start_line", vec![])),
            s_return(e_call("__elephc_headers_sent", vec![])),
        ])
        .build()
}

/// Tests whether `$variable` holds one of `characters`.
fn contains_any(variable: &str, characters: &str) -> Expr {
    e_binop(
        e_call("strpbrk", vec![e_var(variable), e_str(characters)]),
        BinOp::StrictNotEq,
        e_bool(false),
    )
}

/// Builds the guard that throws `ValueError("<function>(): <message>")` when `condition` holds.
fn refuse_if(condition: Expr, message: &str) -> Stmt {
    s_if(condition, vec![throw_value_error(vec![e_str(message)])], vec![], None)
}

/// Builds the throw of a `ValueError` naming the public cookie function.
fn throw_value_error(message: Vec<Expr>) -> Stmt {
    let mut parts = vec![e_var("function"), e_str("(): ")];
    parts.extend(message);
    s_throw(e_new_fq("ValueError", vec![e_concat_all(parts)]))
}

/// Builds `if ($condition) { $cookie .= <text>; }`.
fn append_if(condition: Expr, text: Expr) -> Stmt {
    s_if(
        condition,
        vec![s_assign("cookie", e_concat(e_var("cookie"), text))],
        vec![],
        None,
    )
}

/// Tests whether `$variable` is a nonempty string.
fn is_set(variable: &str) -> Expr {
    e_binop(e_var(variable), BinOp::StrictNotEq, e_str(""))
}

/// Reads the options array into the cookie attributes, with php-src's case-insensitive names.
///
/// `partitioned` is a PHP 8.5 option; earlier profiles refuse it like any unknown name.
fn read_options(php_version: PhpVersion) -> Stmt {
    let is_option = |name: &str| e_binop(e_var("lower"), BinOp::StrictEq, e_str(name));
    let assign = |name: &str, target: CastType| {
        (is_option(name), vec![s_assign(name, e_cast(target, e_var("option")))])
    };
    let mut arms = vec![
        assign("expires", CastType::Int),
        assign("path", CastType::String),
        assign("domain", CastType::String),
        assign("secure", CastType::Bool),
        assign("httponly", CastType::Bool),
        assign("samesite", CastType::String),
    ];
    if php_version >= PhpVersion::Php85 {
        arms.push(assign("partitioned", CastType::Bool));
    }
    s_foreach(
        e_var("expires_or_options"),
        Some("key"),
        "option",
        vec![
            refuse_if(
                e_call("is_int", vec![e_var("key")]),
                "option array cannot have numeric keys",
            ),
            s_assign("spelled", e_cast(CastType::String, e_var("key"))),
            s_assign("lower", e_call("strtolower", vec![e_var("spelled")])),
            s_else_if(
                arms,
                Some(vec![throw_value_error(vec![
                    e_str("option \""),
                    e_var("spelled"),
                    e_str("\" is invalid"),
                ])]),
            ),
        ],
    )
}

/// Declares the implementation behind both cookie functions.
///
/// `$count` is the public call's argument count, which an options array limits to three. The
/// result is false when `header()` refuses the line: after the headers were sent, or for a line
/// break or NUL byte that only an unchecked option can still carry.
fn send_cookie_decl(php_version: PhpVersion) -> Stmt {
    let illegal = |prefix: &str| format!("{prefix} cannot contain {ILLEGAL_CHARACTERS_TEXT}");
    let options_guard = s_if(
        e_binop(e_var("count"), BinOp::Gt, e_int(3)),
        vec![s_throw(e_new_fq(
            "ArgumentCountError",
            vec![e_concat(
                e_var("function"),
                e_str("(): Expects exactly 3 arguments when argument #3 ($expires_or_options) is an array"),
            )],
        ))],
        vec![],
        None,
    );
    let mut body = vec![
        s_assign("expires", e_int(0)),
        s_assign("samesite", e_str("")),
        s_assign("partitioned", e_bool(false)),
        s_if(
            e_call("is_array", vec![e_var("expires_or_options")]),
            vec![options_guard, read_options(php_version)],
            vec![],
            Some(vec![s_assign(
                "expires",
                e_cast(CastType::Int, e_var("expires_or_options")),
            )]),
        ),
        refuse_if(e_not(is_set("name")), "Argument #1 ($name) must not be empty"),
        refuse_if(
            contains_any("name", &format!("={ILLEGAL_CHARACTERS}")),
            &format!("Argument #1 ($name) cannot contain \"=\", {ILLEGAL_CHARACTERS_TEXT}"),
        ),
        refuse_if(
            e_binop(
                e_not(e_var("url_encode")),
                BinOp::And,
                contains_any("value", ILLEGAL_CHARACTERS),
            ),
            &illegal("Argument #2 ($value)"),
        ),
        refuse_if(contains_any("path", ILLEGAL_CHARACTERS), &illegal("\"path\" option")),
        refuse_if(contains_any("domain", ILLEGAL_CHARACTERS), &illegal("\"domain\" option")),
        refuse_if(
            e_binop(e_var("expires"), BinOp::GtEq, e_int(FIRST_REFUSED_EXPIRY)),
            "\"expires\" option cannot have a year greater than 9999",
        ),
        refuse_if(
            e_binop(e_var("partitioned"), BinOp::And, e_not(e_var("secure"))),
            "\"partitioned\" option cannot be used without \"secure\" option",
        ),
        s_if(
            is_set("value"),
            vec![
                s_assign(
                    "cookie",
                    e_concat_all(vec![
                        e_var("name"),
                        e_str("="),
                        e_ternary(
                            e_var("url_encode"),
                            e_call("rawurlencode", vec![e_var("value")]),
                            e_var("value"),
                        ),
                    ]),
                ),
                append_if(
                    e_binop(e_var("expires"), BinOp::Gt, e_int(0)),
                    e_concat_all(vec![
                        e_str("; expires="),
                        e_call("gmdate", vec![e_str("D, d M Y H:i:s"), e_var("expires")]),
                        e_str(" GMT; Max-Age="),
                        e_call(
                            "max",
                            vec![
                                e_int(0),
                                e_binop(e_var("expires"), BinOp::Sub, e_call("time", vec![])),
                            ],
                        ),
                    ]),
                ),
            ],
            vec![],
            // An empty value deletes the cookie through a date in the past.
            Some(vec![s_assign(
                "cookie",
                e_concat(
                    e_var("name"),
                    e_str("=deleted; expires=Thu, 01 Jan 1970 00:00:01 GMT; Max-Age=0"),
                ),
            )]),
        ),
    ];
    for (condition, text) in [
        (is_set("path"), e_concat(e_str("; path="), e_var("path"))),
        (is_set("domain"), e_concat(e_str("; domain="), e_var("domain"))),
        (e_var("secure"), e_str("; secure")),
        (e_var("httponly"), e_str("; HttpOnly")),
        (is_set("samesite"), e_concat(e_str("; SameSite="), e_var("samesite"))),
        (e_var("partitioned"), e_str("; Partitioned")),
    ] {
        body.push(append_if(condition, text));
    }
    body.extend([
        // header() drops trailing whitespace before it refuses a line break, so the result
        // answers for the line that is sent.
        s_assign("sent", e_call("rtrim", vec![e_var("cookie"), e_str(" \t\n\r\x0B\x0C")])),
        s_assign(
            "accepted",
            e_binop(
                e_not(e_call("__elephc_headers_sent", vec![])),
                BinOp::And,
                e_not(contains_any("sent", "\r\n\0")),
            ),
        ),
        s_expr(e_call(
            "header",
            vec![e_concat(e_str("Set-Cookie: "), e_var("cookie")), e_bool(false)],
        )),
        s_return(e_var("accepted")),
    ]);
    function("__elephc_send_cookie")
        .param("function", TypeExpr::Str)
        .param("url_encode", TypeExpr::Bool)
        .param("count", TypeExpr::Int)
        .param("name", TypeExpr::Str)
        .param("value", TypeExpr::Str)
        .param("expires_or_options", t_mixed())
        .param("path", TypeExpr::Str)
        .param("domain", TypeExpr::Str)
        .param("secure", TypeExpr::Bool)
        .param("httponly", TypeExpr::Bool)
        .returns(TypeExpr::Bool)
        .body(body)
        .build()
}

/// Builds the declarations for exactly the named functions, in the canonical order.
pub(crate) fn response_declarations(
    selected: &[&str],
    php_version: PhpVersion,
    web: bool,
) -> Program {
    internal_declarations(|| {
        let mut declarations = Vec::new();
        if selected.contains(&"headers_sent") {
            declarations.push(headers_sent_decl());
        }
        if COOKIE_FUNCTIONS.iter().any(|name| selected.contains(name)) {
            declarations.push(send_cookie_decl(php_version));
        }
        if selected.contains(&"setcookie") {
            declarations.push(cookie_arguments::weak_decl(
                function("setcookie"),
                "setcookie",
                true,
                php_version,
            ));
        }
        if selected.contains(&"setrawcookie") {
            declarations.push(cookie_arguments::weak_decl(
                function("setrawcookie"),
                "setrawcookie",
                false,
                php_version,
            ));
        }
        for name in selected.iter().copied().filter(|name| COOKIE_FUNCTIONS.contains(name)) {
            if let Some((wrapper, url_encode)) = cookie_arguments::wrapper_of(name) {
                declarations.push(cookie_arguments::strict_decl(wrapper, name, url_encode));
                if let Some(callable) = cookie_arguments::callable_name(name) {
                    let returns = TypeExpr::Bool;
                    declarations.push(cookie_arguments::callable_decl(callable, wrapper, name, returns));
                }
            }
        }
        if selected.contains(&"ob_gzhandler") {
            declarations.push(gzip::ob_gzhandler_decl(php_version));
            if let Some((wrapper, _)) = cookie_arguments::wrapper_of("ob_gzhandler") {
                declarations.push(gzip::strict_decl(wrapper));
                if let Some(callable) = cookie_arguments::callable_name("ob_gzhandler") {
                    let returns = gzip::return_type();
                    declarations.push(cookie_arguments::callable_decl(callable, wrapper, "ob_gzhandler", returns));
                }
            }
        }
        if selected.contains(&REQUEST_PARSE_BODY) {
            declarations.extend(request_body::declarations(web));
        }
        declarations
    })
}

/// Prepends the response functions this program needs.
///
/// `autoloaded` describes the autoload closure, as in `crate::version_prelude::inject_if_used`.
/// Injection is hoisted function declarations only, so it cannot change top-level execution order.
///
/// Runs under `crate::compiler_stack::with_compiler_stack`, because its usage scan walks the whole
/// program.
pub fn inject_if_used(
    program: Program,
    php_version: PhpVersion,
    web: bool,
    autoloaded: &AutoloadedFunctions,
    inventory: &mut crate::optimize::reachability::PreludeInventory,
) -> Program {
    crate::compiler_stack::with_compiler_stack(|| {
        use crate::opcache_prelude::detect;
        let any = autoloaded.has_bridge_eval() || detect::program_has_bridge_eval(&program);
        let selected: Vec<&str> = PROBED_FUNCTIONS
            .iter()
            .copied()
            .filter(|name| *name != REQUEST_PARSE_BODY || php_version >= PhpVersion::Php84)
            .filter(|name| {
                (any
                    || (web && COOKIE_FUNCTIONS.contains(name))
                    || autoloaded.references(name)
                    || detect::program_references(&program, name))
                    && !autoloaded.declares(name)
                    && !detect::program_declares_global(&program, name)
            })
            .collect();
        if selected.is_empty() {
            return program;
        }
        // Lowering and the interpreter pick a strict entry point after declaration reachability
        // ran, so keep them all: the strict caller can be in an included or autoloaded file, or
        // in an evaluated fragment.
        let retained: Vec<&str> = selected
            .iter()
            .flat_map(|name| [strict_wrapper_name(name), callable_entry_name(name)])
            .flatten()
            .collect();
        let mut combined =
            response_declarations(&selected, php_version, web);
        inventory.record_program("response", &combined);
        for wrapper in retained {
            inventory.record_required_function("response", wrapper);
        }
        combined.extend(program);
        combined
    })
}

#[cfg(test)]
mod tests {
    //! Purpose:
    //! Unit tests for the pay-for-use selection of the response prelude.
    //!
    //! Called from:
    //! - `cargo test` through Rust's test harness.
    //!
    //! Key details:
    //! - Assertions are on the injected declaration names; behavior is covered end to end.

    use super::*;
    use crate::parser::ast::StmtKind;

    /// Injects the prelude into a parsed fixture and returns the declared function names.
    fn injected(source: &str, web: bool, autoloaded: &AutoloadedFunctions) -> Vec<String> {
        let tokens = crate::lexer::tokenize(source).expect("fixture must tokenize");
        let program = crate::parser::parse(&tokens).expect("fixture must parse");
        let mut inventory = crate::optimize::reachability::PreludeInventory::new();
        inject_if_used(program, PhpVersion::Php85, web, autoloaded, &mut inventory)
            .into_iter()
            .filter_map(|stmt| match stmt.kind {
                StmtKind::FunctionDecl { name, .. } => Some(name),
                _ => None,
            })
            .collect()
    }

    /// Only referenced functions are injected, unless `--web` or an opaque `eval()` needs more.
    #[test]
    fn injects_only_what_the_program_can_call() {
        let none = AutoloadedFunctions::default();
        assert!(injected("<?php echo 1;", false, &none).is_empty());
        assert_eq!(injected("<?php headers_sent();", false, &none), ["headers_sent"]);
        assert_eq!(
            injected("<?php SetCookie('a');", false, &none),
            [
                "__elephc_send_cookie",
                "setcookie",
                "__elephc_setcookie_strict",
                "__elephc_setcookie_callable",
            ]
        );
        assert_eq!(
            injected("<?php echo 1;", true, &none),
            [
                "__elephc_send_cookie",
                "setcookie",
                "setrawcookie",
                "__elephc_setcookie_strict",
                "__elephc_setcookie_callable",
                "__elephc_setrawcookie_strict",
                "__elephc_setrawcookie_callable",
            ]
        );
        let all = [
            "headers_sent",
            "__elephc_send_cookie",
            "setcookie",
            "setrawcookie",
            "__elephc_setcookie_strict",
            "__elephc_setcookie_callable",
            "__elephc_setrawcookie_strict",
            "__elephc_setrawcookie_callable",
            "ob_gzhandler",
            "__elephc_ob_gzhandler_strict",
            "__elephc_ob_gzhandler_callable",
            "request_parse_body",
        ];
        assert_eq!(injected("<?php eval($argv[1]);", false, &none), all);
        let eval = AutoloadedFunctions::for_test(&[], &[], true);
        assert_eq!(injected("<?php echo 1;", false, &eval), all);
        assert_eq!(
            injected("<?php ob_start('ob_gzhandler');", false, &none),
            ["ob_gzhandler", "__elephc_ob_gzhandler_strict", "__elephc_ob_gzhandler_callable"]
        );
    }

    /// A user or vendor declaration of the same global name replaces the injected one.
    #[test]
    fn a_declared_function_is_not_injected() {
        let none = AutoloadedFunctions::default();
        assert_eq!(
            injected("<?php function headers_sent() {} headers_sent();", false, &none),
            ["headers_sent"]
        );
        let vendor = AutoloadedFunctions::for_test(&["setcookie"], &["setcookie"], false);
        assert!(injected("<?php echo 1;", false, &vendor).is_empty());
    }
}
