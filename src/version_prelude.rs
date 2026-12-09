//! Purpose:
//! Injects PHP version/environment functions and the shared INI restore wrapper.
//!
//! Called from:
//! - `crate::pipeline::compile()`, after the OPcache/web preludes and before name
//!   resolution, so a namespaced caller still resolves to the injected declaration.
//!
//! Key details:
//! - Pay-for-use per function, with a per-function redeclaration guard, exactly like the
//!   OPcache prelude: a program that never mentions `zend_version` carries nothing, and a
//!   program that declares its own `ini_restore` keeps it. The reference-detection walk is
//!   shared with the OPcache prelude (`opcache_prelude::detect`) rather than duplicated.
//! - A name a file of the autoload closure references (or declares) counts too:
//!   `crate::autoload::prelude_probe` scans those Composer files for `PROBED_FUNCTIONS`
//!   before they are loaded.
//! - These are declared PHP FUNCTIONS, not builtins, for the same reason `ini_get` /
//!   `ini_set` / `ini_get_all` are (see `opcache_prelude::build::cli_ini_get_decl`): they are
//!   wrappers around configuration, and a real declaration is what makes
//!   `function_exists('zend_version')` report `true`.
//! - `php_sapi_name()` returns the `PHP_SAPI` CONSTANT rather than a second baked literal,
//!   so the two can never drift; `PHP_SAPI` itself is baked from `web_prelude::sapi_name`
//!   by `codegen_support::prescan::collect_constants`.

use crate::parser::ast::{BinOp, CastType, Program, Stmt, TypeExpr};
pub use crate::autoload::prelude_probe::AutoloadedFunctions;
use crate::synthetic_class::{
    e_binop, e_bool, e_call, e_cast, e_concat, e_concat_all, e_const, e_index, e_int, e_new_fq,
    e_not, e_str, e_var, function, internal_declarations, s_assign, s_expr, s_global, s_if,
    s_return, s_throw, t_mixed,
};
use crate::web_prelude::PhpVersion;

/// Every function this prelude injects per name, which `crate::autoload::prelude_probe` also
/// looks for in the autoload closure.
pub(crate) const PROBED_FUNCTIONS: &[&str] = &[
    "zend_version",
    "php_sapi_name",
    "ini_restore",
    "uniqid",
    "constant",
    "get_debug_type",
    "socket_set_timeout",
];

/// `zend_version()`: the Zend Engine version string for the compile target.
///
/// Reference PHP 8.5.6 reports `4.5.6`. elephc reports `4.<minor>.0` — see
/// `PhpVersion::zend_version` for why the patch component is `0` and why claiming a Zend
/// Engine version at all is a *language-profile* statement rather than an engine identity.
/// The version is baked in as a literal at injection time.
fn zend_version_decl(php_version: PhpVersion) -> Stmt {
    function("zend_version")
        .returns(TypeExpr::Str)
        .returning(e_str(php_version.zend_version()))
        .build()
}

/// `php_sapi_name()`: the SAPI name for the compile mode (`cli`, or `cli-server` under
/// `--web`).
///
/// Reference PHP declares this `string|false`; elephc always knows its own mode, so the
/// declaration is `string` and the `false` arm is unreachable — a narrowing, not a
/// divergence in observed values. The value is read from `PHP_SAPI` so the constant and the
/// function are one source of truth (`web_prelude::sapi_name`).
fn php_sapi_name_decl() -> Stmt {
    function("php_sapi_name")
        .returns(TypeExpr::Str)
        .returning(e_const("PHP_SAPI"))
        .build()
}

/// Restores shared Core and mbstring directives while leaving immutable or unknown settings unchanged.
fn ini_restore_decl() -> Stmt {
    function("ini_restore")
        .param("option", TypeExpr::Str)
        .returns(TypeExpr::Void)
        .body(vec![
            // The shared open_basedir restore syncs the global the zip prelude reads.
            s_global("__elephc_zip_open_basedir"),
            crate::shared_ini_prelude::memory_limit_restore(),
            crate::shared_ini_prelude::directive(
                elephc_builtin_contract::mbstring_abi::ini::INI_RESTORE,
            ),
            s_assign("option", e_cast(CastType::String, e_var("option"))),
        ])
        .build()
}

/// Resolves a computed name for `constant()`, matching php-src's case-sensitive lookup.
///
/// The PHP-visible wrapper strips a leading namespace separator, looks the name up in
/// `get_defined_constants()`, and throws the same `\Error` php-src raises for an unknown
/// constant.
fn dynamic_constant_decl() -> Stmt {
    function("__elephc_dynamic_constant")
        .param("name", TypeExpr::Str)
        .returns(t_mixed())
        .body(vec![
            s_assign(
                "name",
                e_call("ltrim", vec![e_var("name"), e_str("\\")]),
            ),
            s_assign("all", e_call("get_defined_constants", vec![e_bool(false)])),
            s_if(
                e_not(e_call(
                    "array_key_exists",
                    vec![e_var("name"), e_var("all")],
                )),
                vec![s_throw(e_new_fq(
                    "Error",
                    vec![e_concat_all(vec![
                        e_str("Undefined constant \""),
                        e_var("name"),
                        e_str("\""),
                    ])],
                ))],
                vec![],
                None,
            ),
            s_return(e_index(e_var("all"), e_var("name"))),
        ])
        .build()
}

/// Declares `uniqid()`, reproducing php-src's time-based identifier and the optional
/// `more_entropy` suffix.
///
/// php-src formats the suffix as `%.8F` of a random 32-bit value scaled to `[0, 10]`, so it
/// is one digit, a dot and eight decimals (`4b3403665fea6.84932563`). The value comes from
/// the CSPRNG, as in php-src, so it leaves the seeded Mt19937 sequence untouched.
fn uniqid_decl() -> Stmt {
    function("uniqid")
        .param_default("prefix", TypeExpr::Str, e_str(""))
        .param_default("more_entropy", TypeExpr::Bool, e_bool(false))
        .returns(TypeExpr::Str)
        .body(vec![
            s_assign("tv", e_call("gettimeofday", vec![])),
            s_if(
                e_var("more_entropy"),
                vec![s_return(e_concat(
                    e_var("prefix"),
                    e_call(
                        "sprintf",
                        vec![
                            e_str("%08x%05x%.8F"),
                            e_index(e_var("tv"), e_str("sec")),
                            e_index(e_var("tv"), e_str("usec")),
                            e_binop(
                                e_binop(
                                    e_call("random_int", vec![e_int(0), e_int(4_294_967_295)]),
                                    BinOp::Div,
                                    e_int(4_294_967_295),
                                ),
                                BinOp::Mul,
                                e_int(10),
                            ),
                        ],
                    ),
                ))],
                vec![],
                None,
            ),
            s_return(e_concat(
                e_var("prefix"),
                e_call(
                    "sprintf",
                    vec![
                        e_str("%08x%05x"),
                        e_index(e_var("tv"), e_str("sec")),
                        e_index(e_var("tv"), e_str("usec")),
                    ],
                ),
            )),
        ])
        .build()
}

/// Declares `get_debug_type()`, matching PHP 8.5's names for scalars, arrays, objects,
/// resources, and closed resources.
///
/// The function is available everywhere, so it is injected pay-for-use like the rest of
/// this prelude.
fn get_debug_type_decl() -> Stmt {
    function("get_debug_type")
        .param("value", t_mixed())
        .returns(TypeExpr::Str)
        .body(vec![
            s_if(
                e_call("is_null", vec![e_var("value")]),
                vec![s_return(e_str("null"))],
                vec![],
                None,
            ),
            s_if(
                e_call("is_bool", vec![e_var("value")]),
                vec![s_return(e_str("bool"))],
                vec![],
                None,
            ),
            s_if(
                e_call("is_int", vec![e_var("value")]),
                vec![s_return(e_str("int"))],
                vec![],
                None,
            ),
            s_if(
                e_call("is_float", vec![e_var("value")]),
                vec![s_return(e_str("float"))],
                vec![],
                None,
            ),
            s_if(
                e_call("is_string", vec![e_var("value")]),
                vec![s_return(e_str("string"))],
                vec![],
                None,
            ),
            s_if(
                e_call("is_array", vec![e_var("value")]),
                vec![s_return(e_str("array"))],
                vec![],
                None,
            ),
            s_if(
                e_call("is_object", vec![e_var("value")]),
                vec![s_return(e_call("get_class", vec![e_var("value")]))],
                vec![],
                None,
            ),
            s_if(
                e_call("is_resource", vec![e_var("value")]),
                vec![s_return(e_concat(
                    e_str("resource ("),
                    e_concat(
                        e_call("get_resource_type", vec![e_var("value")]),
                        e_str(")"),
                    ),
                ))],
                vec![],
                None,
            ),
            s_if(
                e_binop(
                    e_call("gettype", vec![e_var("value")]),
                    BinOp::StrictEq,
                    e_str("resource (closed)"),
                ),
                vec![s_return(e_str("resource (closed)"))],
                vec![],
                None,
            ),
            s_return(e_str("unknown")),
        ])
        .build()
}

/// Declares `socket_set_timeout()`, the alias of `stream_set_timeout()` that PHP 8.5
/// deprecates.
///
/// It is a prelude wrapper rather than a registry alias because the deprecation is a runtime
/// diagnostic every call form must raise, direct or through a callable string. Profiles
/// before 8.5 get the plain forward.
fn socket_set_timeout_decl(php_version: PhpVersion) -> Stmt {
    let mut body = Vec::new();
    if php_version >= PhpVersion::Php85 {
        body.push(s_expr(e_call(
            "__elephc_builtin_deprecated",
            vec![e_str(
                "Function socket_set_timeout() is deprecated since 8.5, use stream_set_timeout() instead",
            )],
        )));
    }
    body.push(s_return(e_call(
        "stream_set_timeout",
        vec![e_var("stream"), e_var("seconds"), e_var("microseconds")],
    )));
    function("socket_set_timeout")
        .param("stream", t_mixed())
        .param("seconds", TypeExpr::Int)
        .param_default("microseconds", TypeExpr::Int, e_int(0))
        .returns(TypeExpr::Bool)
        .body(body)
        .build()
}

/// Prepends the version-surface functions this program actually references.
///
/// Each function is independently detected and independently guarded: a program that
/// references `php_sapi_name` but not `zend_version` gets only the former, and a program that
/// declares its own `ini_restore` gets none of ours for that name. Returns the program
/// unchanged when nothing is needed, so unrelated binaries pay nothing.
///
/// Injection is hoisted function declarations only, so prepending cannot change top-level
/// execution order.
///
/// `autoloaded` describes the autoload closure: a name one of its files references is injected
/// as if the entry program referenced it, and a name one of its files declares is left to that
/// declaration. Callers without an autoload closure pass `&AutoloadedFunctions::default()`.
///
/// Runs under `crate::compiler_stack::with_compiler_stack` (issue #1149): its usage scan walks the
/// whole program, so an embedder calling it without the CLI driver's wrapper gets the same stack
/// budget.
pub fn inject_if_used(
    program: Program,
    php_version: PhpVersion,
    autoloaded: &AutoloadedFunctions,
    inventory: &mut crate::optimize::reachability::PreludeInventory,
) -> Program {
    crate::compiler_stack::with_compiler_stack(|| {
        inject_if_used_on_compiler_stack(program, php_version, autoloaded, inventory)
    })
}

/// The body of [`inject_if_used`], run on the stack `with_compiler_stack` sized.
fn inject_if_used_on_compiler_stack(
    program: Program,
    php_version: PhpVersion,
    autoloaded: &AutoloadedFunctions,
    inventory: &mut crate::optimize::reachability::PreludeInventory,
) -> Program {
    let selected: Vec<&str> = PROBED_FUNCTIONS
        .iter()
        .copied()
        .filter(|name| {
            (autoloaded.references(name)
                || crate::opcache_prelude::detect::program_references(&program, name))
                && !autoloaded.declares(name)
                // Only a GLOBAL user declaration replaces the builtin: a same-named function
                // inside a namespace never collides with it, and `\name()` or the unqualified
                // fallback from another namespace still needs the global one.
                && !crate::opcache_prelude::detect::program_declares_global(&program, name)
                // `constant()` is injected as the helper `__elephc_dynamic_constant`, so the
                // guard must look for that declaration: a program that already carries it (an
                // earlier injection) must not receive a second copy.
                && !(*name == "constant"
                    && crate::opcache_prelude::detect::program_declares_global(
                        &program,
                        "__elephc_dynamic_constant",
                    ))
        })
        .collect();
    if selected.is_empty() {
        return program;
    }
    // The OPcache prelude runs first and already declares the shared `memory_limit` state when
    // `ini_get()` / `ini_set()` / `ini_get_all()` pulled it in; only add it here when
    // `ini_restore()` is the sole consumer.
    let include_memory_state = selected.contains(&"ini_restore")
        && !crate::opcache_prelude::detect::program_declares(
            &program,
            "__elephc_memory_limit_raw",
        );
    let mut combined = version_declarations(&selected, php_version, include_memory_state);
    inventory.record_program("version", &combined);
    combined.extend(program);
    combined
}

/// Builds the declarations for exactly the named functions, in the canonical order.
pub(crate) fn version_declarations(
    selected: &[&str],
    php_version: PhpVersion,
    include_memory_state: bool,
) -> Program {
    internal_declarations(|| {
        let mut declarations = Vec::new();
        if selected.contains(&"zend_version") {
            declarations.push(zend_version_decl(php_version));
        }
        if selected.contains(&"php_sapi_name") {
            declarations.push(php_sapi_name_decl());
        }
        if selected.contains(&"ini_restore") {
            if include_memory_state {
                declarations.extend(crate::shared_ini_prelude::memory_limit_state_decls(
                    &crate::shared_ini_prelude::memory_limit_initial(
                        &crate::codegen_support::ini_overrides(),
                    ),
                ));
            }
            declarations.push(ini_restore_decl());
        }
        if selected.contains(&"uniqid") {
            declarations.push(uniqid_decl());
        }
        if selected.contains(&"constant") {
            declarations.push(dynamic_constant_decl());
        }
        if selected.contains(&"get_debug_type") {
            declarations.push(get_debug_type_decl());
        }
        if selected.contains(&"socket_set_timeout") {
            declarations.push(socket_set_timeout_decl(php_version));
        }
        declarations
    })
}

#[cfg(test)]
mod tests {
    //! Purpose:
    //! Unit tests for pay-for-use selection and version baking in the version prelude.
    //!
    //! Called from:
    //! - `cargo test` through Rust's test harness.
    //!
    //! Key details:
    //! - Assertions are on the injected DECLARATIONS, so a template that stops parsing or a
    //!   detector that stops matching fails here rather than at link time.

    use super::*;
    use crate::parser::ast::StmtKind;

    /// Parses a PHP fixture before version-prelude injection.
    fn parse(source: &str) -> Program {
        let tokens = crate::lexer::tokenize(source).expect("fixture must tokenize");
        crate::parser::parse(&tokens).expect("fixture must parse")
    }

    /// Injects the version prelude with a throwaway declaration inventory.
    fn inject_for_test(program: Program, php_version: PhpVersion) -> Program {
        let mut inventory = crate::optimize::reachability::PreludeInventory::new();
        inject_if_used(program, php_version, &AutoloadedFunctions::default(), &mut inventory)
    }

    /// A name the autoload closure references is injected, and one it declares is left to it.
    #[test]
    fn autoload_closure_references_inject_and_declarations_win() {
        let mut inventory = crate::optimize::reachability::PreludeInventory::new();
        let facts = AutoloadedFunctions::for_test(
            &["php_sapi_name", "zend_version"],
            &["zend_version"],
            false,
        );
        let injected = inject_if_used(
            crate::parser::parse(&crate::lexer::tokenize("<?php echo 1;").unwrap()).unwrap(),
            PhpVersion::default(),
            &facts,
            &mut inventory,
        );
        let declares = |name| crate::opcache_prelude::detect::program_declares(&injected, name);
        assert!(declares("php_sapi_name"));
        assert!(!declares("zend_version"));
        assert!(!declares("ini_restore"));
    }

    /// Returns whether an injected program declares a free function.
    fn declares(program: &Program, expected: &str) -> bool {
        program.iter().any(|stmt| {
            matches!(
                &stmt.kind,
                StmtKind::FunctionDecl { name, .. } if name.eq_ignore_ascii_case(expected)
            )
        })
    }

    /// Regression: a function of the same name inside a namespace is a different function, so
    /// the global builtin is still injected next to it.
    #[test]
    fn namespaced_homonym_does_not_hide_the_global_function() {
        let injected = inject_for_test(
            parse(
                "<?php namespace App; function uniqid(): string { return \"x\"; } \
                 function get_debug_type(string $a, string $b): string { return $a; } \
                 echo \\uniqid(), \\get_debug_type(1);",
            ),
            PhpVersion::default(),
        );
        let global = |name| crate::opcache_prelude::detect::program_declares_global(&injected, name);
        assert!(global("uniqid"));
        assert!(global("get_debug_type"));
    }

    /// A program that references nothing carries no version-prelude declaration.
    #[test]
    fn unrelated_program_gets_nothing() {
        let program = parse("<?php echo 1;");
        let injected = inject_for_test(program, PhpVersion::Php85);
        assert!(!declares(&injected, "zend_version"));
        assert!(!declares(&injected, "php_sapi_name"));
        assert!(!declares(&injected, "ini_restore"));
    }

    /// Each function is injected independently of the others.
    #[test]
    fn each_function_is_injected_independently() {
        let injected = inject_for_test(parse("<?php echo zend_version();"), PhpVersion::Php85);
        assert!(declares(&injected, "zend_version"));
        assert!(!declares(&injected, "php_sapi_name"));
        assert!(!declares(&injected, "ini_restore"));

        let injected = inject_for_test(parse("<?php ini_restore('x');"), PhpVersion::Php85);
        assert!(declares(&injected, "ini_restore"));
        assert!(!declares(&injected, "zend_version"));
    }

    /// A user declaration of the same name wins; the prelude copy is not injected.
    #[test]
    fn user_declaration_is_not_clobbered() {
        let source = "<?php function ini_restore(string $o): void {} ini_restore('x');";
        let injected = inject_for_test(parse(source), PhpVersion::Php85);
        let count = injected
            .iter()
            .filter(|stmt| {
                matches!(
                    &stmt.kind,
                    StmtKind::FunctionDecl { name, .. } if name.eq_ignore_ascii_case("ini_restore")
                )
            })
            .count();
        assert_eq!(count, 1, "the user declaration must be the only one");
    }

    /// Injecting twice must not declare `__elephc_dynamic_constant` twice: the `constant()`
    /// guard looks for the helper, not for a user function named `constant`.
    #[test]
    fn constant_helper_is_injected_once_across_two_injections() {
        let once = inject_for_test(parse("<?php echo constant('PHP_EOL');"), PhpVersion::Php85);
        let twice = inject_for_test(once, PhpVersion::Php85);
        let count = twice
            .iter()
            .filter(|stmt| {
                matches!(
                    &stmt.kind,
                    StmtKind::FunctionDecl { name, .. } if name == "__elephc_dynamic_constant"
                )
            })
            .count();
        assert_eq!(count, 1, "a second injection must reuse the first helper");
    }

    /// The baked Zend version follows the compile-target profile.
    ///
    /// Asserts on the LITERAL the declaration returns, not on the source text that used to
    /// carry it: the version reaches the program as a `StringLiteral` in the built body, so a
    /// profile that stopped being baked in fails here.
    #[test]
    fn zend_version_body_follows_profile() {
        for (profile, expected) in [
            (PhpVersion::Php82, "4.2.0"),
            (PhpVersion::Php83, "4.3.0"),
            (PhpVersion::Php84, "4.4.0"),
            (PhpVersion::Php85, "4.5.0"),
        ] {
            let injected = inject_for_test(parse("<?php echo zend_version();"), profile);
            assert!(declares(&injected, "zend_version"));

            let baked = injected
                .iter()
                .find_map(|stmt| match &stmt.kind {
                    StmtKind::FunctionDecl { name, body, .. } if name == "zend_version" => {
                        body.first().and_then(|first| match &first.kind {
                            StmtKind::Return(Some(expr)) => match &expr.kind {
                                crate::parser::ast::ExprKind::StringLiteral(value) => {
                                    Some(value.clone())
                                }
                                _ => None,
                            },
                            _ => None,
                        })
                    }
                    _ => None,
                })
                .expect("zend_version must return a literal");
            assert_eq!(baked, expected, "{profile:?} must bake {expected}");
        }
    }

    /// A string-literal reference (the `function_exists` / callable form) still injects.
    #[test]
    fn string_literal_reference_injects() {
        let injected = inject_for_test(
            parse("<?php var_dump(function_exists('php_sapi_name'));"),
            PhpVersion::Php85,
        );
        assert!(declares(&injected, "php_sapi_name"));
    }
}
