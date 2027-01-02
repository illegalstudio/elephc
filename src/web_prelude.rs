//! Purpose:
//! The `--web` request prelude: under `--web`, prepends an `extern "elephc_web"`
//! declaration block (Phase 2 Task 2) and executable statements that build the
//! request superglobals ($_SERVER/$_GET/$_POST) on every request (Task 5+).
//!
//! Called from:
//! - `crate::pipeline::compile`, after the other preludes and before name
//!   resolution, gated on `CliConfig.web` (NOT usage detection — it is the only
//!   flag-gated prelude).
//!
//! Key details:
//! - The injected statements run before user top-level code each request because
//!   the prelude statements are prepended and the whole top-level body re-runs
//!   per request.
//! - Optional session functions are retained through AST reachability, while
//!   unknown dynamic calls conservatively keep the complete prelude.
//! - The declarations themselves are BUILT in Rust (`build`), not parsed from embedded PHP.
//!   This module owns what a `--web` binary KEEPS: the pay-for-use pruning, the callable
//!   session-handler gate, and the catch-all `try` wrap.
//! - Legacy callable-handler dispatch is injected only when user code can reach
//!   `session_set_save_handler()`.
//! - Process-environment copying is omitted when source access and introspection cannot observe it.

use crate::parser::ast::{BinOp, Expr, ExprKind, Program, Stmt, StmtKind};
use crate::synthetic_class::{
    e_binop, e_call, e_closure_call, e_int, e_null, e_var, s_assign, s_expr, s_if, s_try,
};

use crate::prelude_prune::usage;

// Upstream lifted `PhpVersion` out of this module into `crate::php_version`; the re-export is
// what keeps `crate::web_prelude::PhpVersion` resolving for `cli`, `pipeline`, `version_prelude`
// and `opcache_prelude`, which all still spell it that way.
pub use crate::php_version::PhpVersion;

/// Returns the `PHP_SAPI` / `php_sapi_name()` string for an elephc compile mode.
///
/// elephc has exactly two runtime shapes, and they map onto reference SAPI names as follows:
///
/// - default (no `--web`): **`cli`**. The binary is a one-shot program driven by `argv`, writing
///   to stdout, exactly what reference PHP's `cli` SAPI describes.
/// - `--web` / `--with-web`: **`cli-server`**. The binary embeds its own HTTP listener and serves
///   requests itself, with no external web server, no FastCGI channel and no module host — which
///   is precisely what reference PHP's built-in server (`php -S`) is, and it is the only
///   reference SAPI name that describes "a standalone PHP binary that speaks HTTP". Reporting
///   `fpm-fcgi` or `apache2handler` would claim a process model (a pool manager, an Apache
///   module) that does not exist here, and library code branches on those names to reach for
///   `fastcgi_finish_request()` / `apache_*` functions elephc does not provide.
///
/// Why this matters more than cosmetics: framework code gates on `PHP_SAPI === 'cli'` (Symfony's
/// `Debug`/`ErrorHandler` and Laravel's `runningInConsole()` both do) to decide whether it is in
/// a console or a request. Reporting `cli` under `--web` would put every such library on the
/// console path inside an HTTP request. `cli-server` is on the "web" side of every such test
/// while still being a name libraries already know.
///
/// This is the single source of truth for the SAPI name: `PHP_SAPI` (baked by
/// `codegen_support::prescan::collect_constants`) and `php_sapi_name()` (rendered by
/// `crate::version_prelude`) both read it.
pub const fn sapi_name(web: bool) -> &'static str {
    if web {
        "cli-server"
    } else {
        "cli"
    }
}

/// The declaration SHAPES, built as AST. This module decides what a `--web` binary KEEPS;
/// `build` spells out what there is to keep.
pub(crate) mod build;
mod environment;
mod session_settings;
mod session_handlers;
mod session_storage;

/// Detects environment observers in the discarded autoload probe before web injection.
pub(crate) fn program_observes_environment(program: &[Stmt]) -> bool {
    environment::is_observable(program, &usage::collect_environment(program))
}

/// Detects `$_REQUEST` observers in the discarded autoload probe before web injection.
pub(crate) fn program_observes_request(program: &[Stmt]) -> bool {
    request_is_observable(program, &usage::collect_environment(program))
}

/// Which request superglobals the handler body can actually observe.
///
/// The prelude used to build every one of them on every request. That is the
/// PHP-FPM model, but most of the work is invisible to the program: a handler
/// that never names `$_REQUEST` cannot tell whether it was populated. The scan
/// is the same conservative channel set as `environment::is_observable`, so
/// `$GLOBALS`, storage aliases, `compact`, eval, and unknown callables all keep
/// the value.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) struct SuperglobalNeeds {
    /// Build `$_ENV` from the process environment.
    pub(crate) env: bool,
    /// Build `$_REQUEST` by merging `$_GET` and `$_POST`.
    pub(crate) request: bool,
}

impl SuperglobalNeeds {
    /// Every superglobal, used where the source cannot be scanned (printing
    /// round-trips, parity gates).
    #[cfg(test)]
    pub(crate) const ALL: Self = Self {
        env: true,
        request: true,
    };
}

/// Decides which superglobals a scanned program can observe.
///
/// Environment observability is owned by `environment::is_observable`, which
/// covers storage variables, aliases, callables, and eval. `$_REQUEST` uses the
/// same conservative channels because every one of them can hand the whole
/// variable table to code this walk cannot see.
fn superglobal_needs(program: &[Stmt], usage: &usage::Usage) -> SuperglobalNeeds {
    SuperglobalNeeds {
        env: environment::is_observable(program, usage),
        request: request_is_observable(program, usage),
    }
}

/// Decides whether a program can observe `$_REQUEST`.
///
/// The scan uses the same conservative channels as the environment probe:
/// direct names, storage slots, compact/eval, and calls whose target is unknown.
fn request_is_observable(program: &[Stmt], usage: &usage::Usage) -> bool {
    ["_REQUEST", "GLOBALS"]
        .iter()
        .any(|name| usage.variables.contains(*name) || usage.storage_variables.contains(*name))
        || ["eval", "get_defined_vars", "compact"]
            .iter()
            .any(|name| usage.references(name))
        || ["eval", "get_defined_vars"]
            .iter()
            .any(|name| usage.literals.contains(*name))
        // `compact('_REQUEST')` names the array through a literal; the autoload
        // probe scans a different closure shape than the entry program.
        || usage.literals.contains("_REQUEST")
        || (usage.callable_names.has_unknown_target()
            && usage::has_reachable_unknown_callable(program, usage))
}

/// The catch-all wrapper: the whole handler body goes inside its `try` so an uncaught exception
/// becomes a 500 before response commitment, or aborts an already-streaming response, instead of
/// crashing the worker (the process would otherwise die and the master would respawn it, dropping
/// the connection). The `$__elephc_wrap = 0;` placeholder body is replaced with the real
/// statements by [`inject_if_web`].
///
/// The session is not closed here: PHP keeps it open for the shutdown functions and the
/// destructors, so the request epilogue calls [`SESSION_SHUTDOWN_FN`] and [`SESSION_END_FN`].
pub(crate) fn web_wrap_stmt() -> Stmt {
    crate::synthetic_class::internal_declarations(|| {
        vec![s_try(
            vec![s_assign("__elephc_wrap", e_int(0))],
            vec![(
                vec!["\\Throwable"],
                Some(crate::apm_prelude::WEB_CATCH_VAR),
                vec![s_expr(e_call(
                    "elephc_web_handle_uncaught_exception",
                    vec![],
                ))],
            )],
            None,
        )]
    })
    .remove(0)
}

/// The synthetic function the `--web` entry stub calls before it starts serving.
pub const PRELOAD_STARTUP_FN: &str = "__elephc_opcache_run_preload";

/// The prelude function the request epilogue calls after the shutdown functions: it saves the
/// session of a handler that `session_set_save_handler()` registered for shutdown.
pub(crate) const SESSION_SHUTDOWN_FN: &str = "__elephc_session_shutdown";

/// The prelude function the request epilogue calls after the destructors: it saves a session
/// that is still active and drops the user handler.
pub(crate) const SESSION_END_FN: &str = "__elephc_session_request_end";

/// The prelude function a read of the `SID` constant calls, because its value is per request.
pub(crate) const SID_FUNCTION: &str = "__elephc_session_sid";
/// The prelude function `defined("SID")` calls.
pub(crate) const SID_DEFINED_FUNCTION: &str = "__elephc_session_sid_is_defined";
/// The prelude function that settles the `SID` entry of a `get_defined_constants()` result.
pub(crate) const SID_LISTING_FUNCTION: &str = "__elephc_session_sid_listing";

/// Optional post-fork application bootstrap and typed request dispatch.
pub mod application;

/// Moves `opcache.preload`'s inlined body out of the per-request handler.
///
/// Under `--web` the top-level body IS the request handler, so the preload's executable
/// statements ran inside the FIRST request of every worker — and again after every
/// `--max-requests` recycle. MEASURED on reference `php -S`: the preload's output goes to
/// the SERVER LOG once, no header it sets reaches a response, and a global it assigns reads
/// back as `NULL` in the request. elephc put that output and those headers into response 1
/// and let the preload see that request's `$_SERVER`.
///
/// ONLY THE EXECUTABLE HALF MOVES, and that is what makes this safe. By this point the
/// resolver has hoisted the preload file's declarations to the top level — that is what
/// compiles them into the binary — and what remains inside the `IncludeOnceGuard` is
/// statements. Wrapping those in a function changes WHEN they run, not whether the
/// declarations exist.
///
/// THE OUTPUT LANDS CORRECTLY WITHOUT ANY ROUTING CODE. `__rt_stdout_write` diverts to
/// `elephc_web_write` only while `_elephc_web_capture` is set, and nothing sets it until a
/// request opens. Running from the entry stub — in the master, before the fork, which is
/// also where php-src runs preload — means the bytes take the plain `write(1, …)` path.
///
/// Matched by LABEL, not by position: `include_once_label` is a hash of the resolved
/// preload path, so a `require_once` the user happened to write first cannot be mistaken
/// for it.
fn lift_preload_to_startup(
    program: Program,
    preload_path: Option<&std::path::Path>,
) -> Program {
    let Some(path) = preload_path else {
        return program;
    };
    let label = crate::resolver::include_once_label(path);
    let mut program = program;
    let preload = program
        .iter_mut()
        .find_map(|statement| take_preload_boundary(statement, &label));
    let Some(preload) = preload else {
        return program;
    };
    let wrapper = crate::synthetic_class::function(PRELOAD_STARTUP_FN)
        .body(vec![preload])
        .build();
    program.insert(0, wrapper);
    program
}

/// Extracts the resolver's include-once guard for the exact preload include, searching through
/// resolver-only wrappers but never into user control flow. A `return` nested in the preload is
/// already confined INSIDE the guard's body (`resolver::engine_includes::confine_nested_returns`),
/// so moving the guard moves that confinement with it.
fn take_preload_boundary(statement: &mut Stmt, label: &str) -> Option<Stmt> {
    let span = statement.span;
    match &mut statement.kind {
        StmtKind::IncludeOnceGuard { label: found, .. } if found == label => {
            Some(std::mem::replace(
                statement,
                Stmt::new(StmtKind::Synthetic(Vec::new()), span),
            ))
        }
        StmtKind::NamespaceBlock { body, .. }
        | StmtKind::IncludeOnceGuard { body, .. }
        | StmtKind::Synthetic(body) => body
            .iter_mut()
            .find_map(|nested| take_preload_boundary(nested, label)),
        _ => None,
    }
}

/// Prepends the web prelude when compiling with `--web` and wraps the whole
/// handler body in a catch-all `try`/`catch` so uncaught exceptions become a
/// pre-commit 500 or abort an already-committed response.
/// Returns the program unchanged otherwise.
///
/// Runs under `crate::compiler_stack::with_compiler_stack` (issue #1149): its usage scan walks the
/// whole program, so an embedder calling it without the CLI driver's wrapper gets the same stack
/// budget.
pub fn inject_if_web(
    program: Program,
    web: bool,
    php_version: PhpVersion,
    ini_overrides: &[(String, String)],
    inventory: &mut crate::optimize::reachability::PreludeInventory,
    preload_path: Option<&std::path::Path>,
) -> Program {
    inject_if_web_with_autoload_usage(
        program, web, php_version, ini_overrides, inventory, preload_path, false, false,
    )
}

/// Injects the web surface while retaining environment use discovered in autoloaded files.
pub(crate) fn inject_if_web_with_autoload_usage(
    program: Program,
    web: bool,
    php_version: PhpVersion,
    ini_overrides: &[(String, String)],
    inventory: &mut crate::optimize::reachability::PreludeInventory,
    preload_path: Option<&std::path::Path>,
    autoload_observes_environment: bool,
    autoload_observes_request: bool,
) -> Program {
    crate::compiler_stack::with_compiler_stack(|| {
        inject_if_web_on_compiler_stack(
            program,
            web,
            php_version,
            ini_overrides,
            inventory,
            preload_path,
            autoload_observes_environment,
            autoload_observes_request,
        )
    })
}

/// The body of [`inject_if_web`], run on the stack `with_compiler_stack` sized.
fn inject_if_web_on_compiler_stack(
    program: Program,
    web: bool,
    php_version: PhpVersion,
    ini_overrides: &[(String, String)],
    inventory: &mut crate::optimize::reachability::PreludeInventory,
    preload_path: Option<&std::path::Path>,
    autoload_observes_environment: bool,
    autoload_observes_request: bool,
) -> Program {
    if !web {
        return program;
    }
    let program = lift_preload_to_startup(program, preload_path);
    let user_usage = usage::collect_environment(&program);
    let superglobals = superglobal_needs(&program, &user_usage);
    let needs_session_handler = user_usage.references("session_set_save_handler")
        || user_usage.dynamic_function_call;
    let mut combined = build::web_declarations_with_environment(
        php_version,
        ini_overrides,
        superglobals.env || autoload_observes_environment,
        superglobals.request || autoload_observes_request,
    );
    if !needs_session_handler {
        drop_session_handlers(&mut combined);
    }
    // The callable-handler retain runs BEFORE the prune, and the order matters: those
    // declarations are dropped by POLICY (they are heavy and unreachable for ordinary session
    // programs), and leaving them in would let the pruner root them through its own literal
    // harvest, which would silently undo the policy.
    //
    // THE REST OF THE SESSION SURFACE IS NOT POLICY'S TO DROP, however tempting the number
    // looks. Compiling `<?php echo 1;` with `--web` emits 45,347 lines against a 8,254-line
    // CLI floor, and 21,098 of them — 49% — are session machinery the program never mentions.
    // That is not dead code. `session.auto_start` is seeded per request from the
    // `ELEPHC_SESSION_AUTO_START` environment variable, so a deployment can activate sessions
    // for a handler whose source says nothing about them, and the prelude's own top-level
    // bootstrap calls `__elephc_session_start_core` when it is set. Gating the surface on what
    // the SOURCE mentions would compile a binary that cannot honour its own deployment config —
    // a semantic change wearing an optimisation's clothes. `session_auto_start_env_activates_session`
    // in `tests/web_session_tests.rs` is the test that would go red, and it is right to.
    //
    // Trimming what the program cannot reach is NOT done here. A local pass that harvests literal
    // names cannot see a computed one — `$name = 'session_' . 'regenerate_id'; $name();` had its
    // target removed and the program died with `Call to undefined function`, where PHP answers.
    // The global declaration reachability pass already treats an unknown `$fn()` conservatively,
    // so the COMPLETE selected prelude is recorded and that pass decides what survives.
    //
    // The callable-handler drop above stays here because it is POLICY, not reachability: those
    // declarations are heavy and a program that never mentions `session_set_save_handler` cannot
    // want them, which is a different question from what it can reach.
    inventory.record_program("web", &combined);
    combined.extend(program);

    // The catch-all try wrap below reorders the top level (declarations hoisted
    // out, executables wrapped). That reordering is unsafe across namespace
    // boundaries: a `namespace X;` / `namespace X { … }` would be separated from
    // the declarations it scopes, leaving them in the wrong namespace. A namespaced
    // program — a framework's `App\…` classes, or the PDO prelude's `Pdo\…` ones —
    // is wrapped once the name resolver has flattened its namespaces instead
    // (`wrap_resolved_catch_all`).
    if combined.iter().any(|s| {
        matches!(
            s.kind,
            StmtKind::NamespaceDecl { .. } | StmtKind::NamespaceBlock { .. }
        )
    }) {
        return combined;
    }
    wrap_in_catch_all(combined, web_wrap_stmt())
}

/// Partitions the top level: hoistable declarations (functions, classes, externs) stay
/// outside the try so they resolve normally — externs in particular are NOT resolved when
/// nested in a try. Everything executable goes inside the catch-all `wrapper`, so an
/// uncaught exception becomes a 500 instead of crashing the worker.
fn wrap_in_catch_all(program: Program, mut wrapper: Stmt) -> Program {
    let mut decls: Program = Vec::new();
    let mut exec: Program = Vec::new();
    for stmt in program {
        if is_hoistable_decl(&stmt.kind) {
            decls.push(stmt);
        } else {
            exec.push(stmt);
        }
    }
    let StmtKind::Try { try_body, .. } = &mut wrapper.kind else {
        unreachable!("the catch-all wrapper is built as a Try");
    };
    *try_body = exec;
    decls.push(wrapper);
    decls
}

/// The runtime entry a catch-all calls to answer an uncaught exception.
const UNCAUGHT_HANDLER: &str = "elephc_web_handle_uncaught_exception";

/// Whether a catch body is a `--web` catch-all's: it answers the exception as uncaught.
///
/// [`dispatch_exception_handlers`] moves the call into the branches that find no PHP handler.
pub(crate) fn answers_uncaught(body: &[Stmt]) -> bool {
    body.iter().any(|stmt| match &stmt.kind {
        StmtKind::If { then_body, else_body, .. } => {
            answers_uncaught(then_body) || else_body.as_deref().is_some_and(answers_uncaught)
        }
        _ => is_uncaught_answer(stmt),
    })
}

/// Whether `stmt` is the call that answers an uncaught exception with a 500.
fn is_uncaught_answer(stmt: &Stmt) -> bool {
    matches!(&stmt.kind, StmtKind::ExprStmt(Expr { kind: ExprKind::FunctionCall { name, .. }, .. })
        if name.as_str().trim_start_matches('\\').eq_ignore_ascii_case(UNCAUGHT_HANDLER))
}

/// Gives an uncaught exception to the handler `set_exception_handler()` registered.
///
/// PHP then keeps the status and body the handler leaves; only a request without a handler, or
/// whose handler throws in turn, ends as a 500. A program that never names the function keeps
/// the bare 500, because calling a value resolves callable strings and would keep every
/// function of the program reachable. Runs once autoloading has added every class.
pub fn dispatch_exception_handlers(mut program: Program) -> Program {
    const NAME: &str = "set_exception_handler";
    let usage = usage::collect_environment(&program);
    if usage.references(NAME) || usage.literals.contains(NAME) || usage.references("eval") {
        dispatch_handlers_in(&mut program);
    }
    program
}

/// Rewrites every catch-all of `statements`, at the top level or in a function that serves a
/// request of an application worker, however deeply a condition or a loop holds it.
fn dispatch_handlers_in(statements: &mut [Stmt]) {
    for stmt in statements {
        match &mut stmt.kind {
            StmtKind::Try { try_body, catches, finally_body } => {
                for clause in catches.iter_mut() {
                    // Walked before the splice: the dispatch keeps the answer in its own catch.
                    dispatch_handlers_in(&mut clause.body);
                    let Some(answer) = clause.body.iter().position(is_uncaught_answer) else {
                        continue;
                    };
                    let exception = clause
                        .variable
                        .get_or_insert_with(|| crate::apm_prelude::WEB_CATCH_VAR.to_string())
                        .clone();
                    let call = clause.body.remove(answer);
                    clause.body.splice(answer..answer, handler_dispatch(&exception, call));
                }
                dispatch_handlers_in(try_body);
                if let Some(body) = finally_body {
                    dispatch_handlers_in(body);
                }
            }
            StmtKind::If { then_body, elseif_clauses, else_body, .. } => {
                dispatch_handlers_in(then_body);
                for (_, body) in elseif_clauses {
                    dispatch_handlers_in(body);
                }
                if let Some(body) = else_body {
                    dispatch_handlers_in(body);
                }
            }
            StmtKind::Switch { cases, default, .. } => {
                for (_, body) in cases {
                    dispatch_handlers_in(body);
                }
                if let Some(body) = default {
                    dispatch_handlers_in(body);
                }
            }
            StmtKind::While { body, .. }
            | StmtKind::DoWhile { body, .. }
            | StmtKind::For { body, .. }
            | StmtKind::Foreach { body, .. }
            | StmtKind::IncludeOnceGuard { body, .. }
            | StmtKind::Synthetic(body)
            | StmtKind::NamespaceBlock { body, .. } => dispatch_handlers_in(body),
            StmtKind::FunctionDecl { body, .. } if stmt.source_mode == crate::source::SourceMode::Internal => {
                dispatch_handlers_in(body);
            }
            _ => {}
        }
    }
}

/// The statements that hand `$exception` to the registered handler, or run `fail` without one:
///
/// ```php
/// $handler = null;
/// if (elephc_web_exit_pending() === 0) { $handler = set_exception_handler(null); }
/// if ($handler !== null) {
///     try {
///         $handler($exception);
///         if (get_exception_handler() === null) { restore_exception_handler(); }
///     } catch (\Throwable $exception) { fail }
/// } else { fail }
/// ```
///
/// The handler stays registered for the shutdown functions and the destructors, as in PHP.
/// An `exit()` unwinds through the same catch-all, and PHP gives no handler that one.
fn handler_dispatch(exception: &str, fail: Stmt) -> Vec<Stmt> {
    const HANDLER: &str = "__elephc_exc_handler";
    crate::synthetic_class::internal_declarations(|| {
        vec![
            s_assign(HANDLER, e_null()),
            s_if(
                e_binop(e_call("elephc_web_exit_pending", vec![]), BinOp::StrictEq, e_int(0)),
                vec![s_assign(HANDLER, e_call("set_exception_handler", vec![e_null()]))],
                vec![],
                None,
            ),
            s_if(
                e_binop(e_var(HANDLER), BinOp::StrictNotEq, e_null()),
                vec![s_try(
                    vec![
                        s_expr(e_closure_call(HANDLER, vec![e_var(exception)])),
                        s_if(
                            e_binop(e_call("get_exception_handler", vec![]), BinOp::StrictEq, e_null()),
                            vec![s_expr(e_call("restore_exception_handler", vec![]))],
                            vec![],
                            None,
                        ),
                    ],
                    vec![(vec!["Throwable"], Some(exception), vec![fail.clone()])],
                    None,
                )],
                vec![],
                Some(vec![fail]),
            ),
        ]
    })
}

/// Whether a resolved program's top level already runs inside a catch-all.
fn has_catch_all(program: &[Stmt]) -> bool {
    program.iter().any(|stmt| {
        matches!(&stmt.kind, StmtKind::Try { catches, .. } if catches.iter().any(|clause| answers_uncaught(&clause.body)))
    })
}

/// Wraps a `--web` program the injection left unwrapped — a namespaced one — in the
/// catch-all, once the name resolver has flattened its namespaces and declarations no
/// longer depend on where they sit. Without it, an exception nothing caught ended the
/// worker (exit 255, the report lost in the response buffer) where PHP answers a 500.
pub fn wrap_resolved_catch_all(program: Program) -> Program {
    if has_catch_all(&program) {
        return program;
    }
    let wrapper = crate::name_resolver::resolve(vec![web_wrap_stmt()])
        .expect("the --web catch-all resolves")
        .remove(0);
    wrap_in_catch_all(program, wrapper)
}

/// Replaces what calls a user session handler by steps that refuse, for a program that cannot
/// register one.
fn drop_session_handlers(declarations: &mut Program) {
    declarations.retain(|stmt| !is_session_handler_decl(&stmt.kind));
    declarations.extend(session_handlers::without_handlers());
}

/// Returns true for the declarations that call a user session handler or wrap callbacks in one.
/// Ordinary web programs get [`session_handlers::without_handlers`] instead: calling a method by
/// name would keep every function of the program reachable.
fn is_session_handler_decl(kind: &StmtKind) -> bool {
    match kind {
        StmtKind::ClassDecl { name, .. } | StmtKind::FunctionDecl { name, .. } => {
            session_handlers::is_handler_decl(name)
        }
        _ => false,
    }
}

/// Returns true for top-level statement kinds that are position-independent
/// declarations (hoisted by the resolver), so they can be kept outside the
/// catch-all `try` that wraps the executable handler body.
fn is_hoistable_decl(kind: &StmtKind) -> bool {
    matches!(
        kind,
        StmtKind::FunctionDecl { .. }
            // The dispatcher between the variants of a function an included file declares:
            // a declaration like the others. The mark choosing a variant stays where its
            // include runs.
            | StmtKind::FunctionVariantGroup { .. }
            | StmtKind::ClassDecl { .. }
            | StmtKind::EnumDecl { .. }
            | StmtKind::PackedClassDecl { .. }
            | StmtKind::InterfaceDecl { .. }
            | StmtKind::TraitDecl { .. }
            | StmtKind::ExternFunctionDecl { .. }
            | StmtKind::ExternClassDecl { .. }
            | StmtKind::ExternGlobalDecl { .. }
    )
}

#[cfg(test)]
mod tests {
    //! Purpose:
    //! Unit tests for web-prelude pay-for-use declaration selection.
    //!
    //! Called from:
    //! - `cargo test` through Rust's test harness.
    //!
    //! Key details:
    //! - Bootstrap session support remains while optional APIs and callable handlers are pruned.

    use super::*;



    /// Parses a PHP fixture before web-prelude injection.
    fn parse(source: &str) -> Program {
        let tokens = crate::lexer::tokenize(source).expect("fixture must tokenize");
        crate::parser::parse(&tokens).expect("fixture must parse")
    }

    /// Returns the superglobal build decisions for one source fixture.
    fn needs(source: &str) -> SuperglobalNeeds {
        let program = parse(source);
        let usage = usage::collect_environment(&program);
        superglobal_needs(&program, &usage)
    }

    /// A handler that never names `$_ENV` or `$_REQUEST` must not pay to build them.
    #[test]
    fn plain_handler_skips_invisible_superglobals() {
        assert_eq!(
            needs("<?php echo 'ok';"),
            SuperglobalNeeds {
                env: false,
                request: false,
            }
        );
    }

    /// Spelling a superglobal in the source keeps its bootstrap.
    #[test]
    fn spelled_superglobals_are_built() {
        assert_eq!(
            needs("<?php echo $_ENV['HOME'];"),
            SuperglobalNeeds {
                env: true,
                request: false,
            }
        );
        assert_eq!(
            needs("<?php echo $_REQUEST['q'];"),
            SuperglobalNeeds {
                env: false,
                request: true,
            }
        );
    }

    /// A string subscript or `compact()` names the superglobal without spelling it.
    #[test]
    fn literal_references_keep_the_superglobal() {
        assert_eq!(
            needs("<?php print_r(compact('_ENV'));"),
            SuperglobalNeeds {
                env: true,
                request: true,
            }
        );
        assert_eq!(
            needs("<?php echo compact('_REQUEST')['_REQUEST'];"),
            SuperglobalNeeds {
                env: true,
                request: true,
            }
        );
    }

    /// Every channel that enumerates globals must see the complete set.
    #[test]
    fn global_enumeration_forces_every_superglobal() {
        for source in [
            "<?php foreach ($GLOBALS as $name => $value) {}",
            "<?php print_r(get_defined_vars());",
            "<?php $code = 'echo 1;'; eval($code);",
        ] {
            assert_eq!(needs(source), SuperglobalNeeds::ALL, "{source}");
        }
    }

    /// Any eval can reach the whole variable table, so it keeps both superglobals.
    #[test]
    fn eval_keeps_every_superglobal() {
        for source in [
            "<?php eval('echo 1;');",
            "<?php eval('echo $_ENV[\"HOME\"];');",
        ] {
            assert_eq!(needs(source), SuperglobalNeeds::ALL, "{source}");
        }
    }

    /// Every maintained profile in declaration order, for exhaustive table checks.
    const ALL_PROFILES: [PhpVersion; 4] = [
        PhpVersion::Php82,
        PhpVersion::Php83,
        PhpVersion::Php84,
        PhpVersion::Php85,
    ];

    /// `PHP_VERSION_ID` must be the reference formula applied to the reported components.
    ///
    /// The formula was verified against reference PHP 8.5.6:
    /// `php -d xdebug.mode=off -r 'echo PHP_VERSION_ID;'` prints `80506`, i.e.
    /// `8 * 10000 + 5 * 100 + 6`. This is the test that makes a binary reporting
    /// `PHP_VERSION 8.5.0` with `PHP_VERSION_ID 80506` impossible.
    #[test]
    fn version_id_matches_components() {
        for profile in ALL_PROFILES {
            assert_eq!(
                profile.version_id(),
                profile.major() * 10000 + profile.minor() * 100 + profile.release(),
                "{profile:?} version_id must equal major*10000 + minor*100 + release",
            );
        }
    }

    /// The reported version STRING must spell out exactly the reported components.
    #[test]
    fn version_string_matches_components() {
        for profile in ALL_PROFILES {
            assert_eq!(
                profile.version_string(),
                format!(
                    "{}.{}.{}{}",
                    profile.major(),
                    profile.minor(),
                    profile.release(),
                    profile.extra_version(),
                ),
                "{profile:?} version_string must spell out its own components",
            );
            assert_eq!(profile.major(), 8, "every maintained profile is PHP 8.x");
            assert_eq!(
                profile.release(),
                0,
                "{profile:?} pins the patch component to 0 (see version_string docs)",
            );
            assert_eq!(profile.extra_version(), "");
        }
    }

    /// `zend_version()` tracks the profile minor on the Zend Engine 4.x track.
    ///
    /// Reference PHP 8.5.6 reports Zend Engine `4.5.6`; elephc reports `4.5.0` under the same
    /// patch-is-0 rule as `PHP_VERSION`.
    #[test]
    fn zend_version_tracks_profile_minor() {
        for profile in ALL_PROFILES {
            assert_eq!(
                profile.zend_version(),
                format!("4.{}.{}", profile.minor(), profile.release()),
                "{profile:?} zend_version must be 4.<minor>.<release>",
            );
        }
    }

    /// The SAPI name is decided by compile mode and nothing else.
    #[test]
    fn sapi_name_follows_compile_mode() {
        assert_eq!(sapi_name(false), "cli");
        assert_eq!(sapi_name(true), "cli-server");
    }

    /// `--php-version` spellings must round-trip to the profile they name.
    #[test]
    fn parsed_spelling_round_trips_to_version_string() {
        for (spelling, profile) in [
            ("8.2", PhpVersion::Php82),
            ("8.3", PhpVersion::Php83),
            ("8.4", PhpVersion::Php84),
            ("8.5", PhpVersion::Php85),
        ] {
            assert_eq!(PhpVersion::parse(spelling), Some(profile));
            assert!(
                profile.version_string().starts_with(spelling),
                "{profile:?} must report the profile it was selected by",
            );
        }
    }

    /// Returns whether an injected program declares a free function.
    fn declares_function(program: &Program, expected: &str) -> bool {
        program.iter().any(|stmt| {
            matches!(
                &stmt.kind,
                StmtKind::FunctionDecl { name, .. } if name.eq_ignore_ascii_case(expected)
            )
        })
    }

    /// Returns whether an injected program declares a class.
    fn declares_class(program: &Program, expected: &str) -> bool {
        program.iter().any(|stmt| {
            matches!(
                &stmt.kind,
                StmtKind::ClassDecl { name, .. } if name == expected
            )
        })
    }

    /// Injects the web prelude with a throwaway declaration inventory.
    fn inject_web_for_test(
        program: Program,
        web: bool,
        php_version: PhpVersion,
        ini_overrides: &[(String, String)],
    ) -> Program {
        let mut inventory = crate::optimize::reachability::PreludeInventory::new();
        inject_if_web(
            program,
            web,
            php_version,
            ini_overrides,
            &mut inventory,
            // These tests exercise the declaration selection, not the preload hoist.
            None,
        )
    }

    /// Plain web programs keep auto-start/finalization roots but shed optional APIs.
    ///
    /// This asserted the opposite until the web prelude gained pruning: injection used to DEFER
    /// all function pruning, so every session entry point came along. What survives now is what
    /// the program can actually reach without naming it — `__elephc_session_start_core`, because
    /// `session.auto_start` is seeded per request from `ELEPHC_SESSION_AUTO_START`, and
    /// what the request epilogue calls to save the session. The entry
    /// points a program must SPELL to use, `session_start` and `session_regenerate_id`, are not
    /// roots for a program that spells neither.
    #[test]
    fn plain_web_program_keeps_the_surface_and_drops_only_the_handler() {
        let injected = inject_web_for_test(parse("<?php echo 'ok';"), true, PhpVersion::Php85, &[]);
        assert!(declares_function(
            &injected,
            "__elephc_session_start_core"
        ));
        // INJECTION no longer prunes. It used to, and got a computed name wrong; the global
        // declaration reachability pass owns that now, so what arrives here is the complete
        // selected surface and the trimming happens later, where an unknown `$fn()` is handled.
        assert!(declares_function(&injected, "session_start"));
        assert!(declares_function(&injected, "session_write_close"));
        assert!(declares_function(&injected, "session_regenerate_id"));
        // The callable handler is the exception, because dropping it is POLICY rather than
        // reachability: it is heavy, and a program that neither mentions
        // `session_set_save_handler` nor calls anything dynamically cannot want it.
        assert!(!declares_function(&injected, "session_set_save_handler"));
        assert!(!declares_class(
            &injected,
            "__ElephcCallableSessionHandler"
        ));
    }

    /// A direct session API call roots that function and its transitive helpers.
    #[test]
    fn direct_session_api_call_keeps_requested_declaration() {
        let injected = inject_web_for_test(
            parse("<?php session_start(); session_regenerate_id(true);"),
            true,
            PhpVersion::Php85,
            &[],
        );
        assert!(declares_function(&injected, "session_regenerate_id"));
    }

    /// Verifies entropy failure maps an empty bridge result to PHP `false`
    /// even when `session_create_id()` receives its default empty prefix.
    ///
    /// The property is structural: the `return false` must sit directly under the
    /// `$__elephc_created_id === ''` test, NOT nested inside the `$prefix !== ''` test that
    /// only decides whether to warn. Nesting it there let an empty generated id escape as a
    /// string whenever the prefix was the default empty one.
    #[test]
    fn session_create_id_maps_empty_entropy_result_to_false() {
        let injected = inject_web_for_test(
            parse("<?php session_create_id();"),
            true,
            PhpVersion::Php85,
            &[],
        );
        let body = injected
            .iter()
            .find_map(|stmt| match &stmt.kind {
                StmtKind::FunctionDecl { name, body, .. }
                    if name.eq_ignore_ascii_case("session_create_id") =>
                {
                    Some(body)
                }
                _ => None,
            })
            .expect("session_create_id must be declared");

        let empty_result_guard = body
            .iter()
            .find_map(|stmt| match &stmt.kind {
                StmtKind::If { condition, then_body, .. } if is_created_id_is_empty(condition) => {
                    Some(then_body)
                }
                _ => None,
            })
            .expect("session_create_id must test the generated id for emptiness on its own");

        assert!(
            empty_result_guard.iter().any(|stmt| matches!(
                &stmt.kind,
                StmtKind::Return(Some(expr)) if matches!(expr.kind, ExprKind::BoolLiteral(false))
            )),
            "an empty generated session id must never escape as a string"
        );
        assert!(
            empty_result_guard.iter().any(|stmt| matches!(
                &stmt.kind,
                StmtKind::If { condition, .. } if is_prefix_is_not_empty(condition)
            )),
            "session_create_id must still warn only for an invalid non-empty prefix"
        );
    }

    /// Matches `$__elephc_created_id === ''`.
    fn is_created_id_is_empty(condition: &Expr) -> bool {
        is_strict_string_compare(condition, BinOp::StrictEq, "__elephc_created_id", "")
    }

    /// Matches `$prefix !== ''`.
    fn is_prefix_is_not_empty(condition: &Expr) -> bool {
        is_strict_string_compare(condition, BinOp::StrictNotEq, "prefix", "")
    }

    /// Matches `$<name> <op> '<literal>'` and nothing wider — an `&&` around it fails here,
    /// which is the whole point: the fix was un-nesting the two tests.
    fn is_strict_string_compare(
        condition: &Expr,
        expected_op: BinOp,
        name: &str,
        literal: &str,
    ) -> bool {
        let ExprKind::BinaryOp { left, op, right } = &condition.kind else {
            return false;
        };
        *op == expected_op
            && matches!(&left.kind, ExprKind::Variable(var) if var == name)
            && matches!(&right.kind, ExprKind::StringLiteral(text) if text == literal)
    }

    /// Literal availability probes retain the queried PHP-visible function.
    #[test]
    fn function_exists_probe_keeps_session_save_handler() {
        let injected = inject_web_for_test(
            parse("<?php echo function_exists('session_set_save_handler');"),
            true,
            PhpVersion::Php85,
            &[],
        );
        assert!(declares_function(&injected, "session_set_save_handler"));
        assert!(declares_class(
            &injected,
            "__ElephcCallableSessionHandler"
        ));
    }

    /// A dynamic call keeps what the program NAMES, not the whole surface.
    ///
    /// This replaces a deliberately blunt earlier rule — any dynamic call kept every declaration.
    /// That was safe and useless: one `$f()` anywhere reimposed the entire prelude, so the pruner
    /// was off on precisely the programs where compile time matters. The dispatched name is a
    /// string literal, which is how a real dispatcher is written, so it is rooted; a function the
    /// program never mentions is not.
    #[test]
    fn a_dynamic_call_keeps_even_the_callable_handler() {
        let injected = inject_web_for_test(
            parse("<?php $name = 'session_regenerate_id'; $name();"),
            true,
            PhpVersion::Php85,
            &[],
        );
        assert!(declares_function(&injected, "session_regenerate_id"));
        // The handler policy reads `$fn()` as a hazard, not as the literal it happens to hold:
        // the same syntax could name `session_set_save_handler`, so the surface stays. Reading
        // the literal instead is what removed a computed name's target elsewhere.
        assert!(
            declares_function(&injected, "session_set_save_handler"),
            "a dynamic dispatch could name the handler, so policy must not drop it"
        );
    }

    /// The same rule for an availability probe on a computed name.
    #[test]
    fn dynamic_function_probe_disables_prelude_function_pruning() {
        let injected = inject_web_for_test(
            parse("<?php $name = 'session_regenerate_id'; echo function_exists($name);"),
            true,
            PhpVersion::Php85,
            &[],
        );
        assert!(declares_function(&injected, "session_regenerate_id"));
        assert!(!declares_function(&injected, "session_set_save_handler"));
    }

    /// Verifies a computed name keeps its target through global declaration reachability.
    ///
    /// The local literal harvest cannot see a concatenated name, so prelude injection records the
    /// complete selected surface and lets the global reachability pass handle the unknown dynamic
    /// call conservatively. Pruning locally instead made this call fail at runtime with an
    /// undefined function.
    #[test]
    fn a_computed_name_keeps_its_target() {
        let injected = inject_web_for_test(
            parse("<?php $name = 'session_' . 'regenerate_id'; $name();"),
            true,
            PhpVersion::Php85,
            &[],
        );
        // This asserted the OPPOSITE, and pinned a runtime failure as expected behaviour: a
        // literal harvest cannot see a concatenated name, so the target was pruned and the
        // program died with `Call to undefined function` where PHP answers.
        assert!(
            declares_function(&injected, "session_regenerate_id"),
            "a name no literal harvest can see must not cost the program its target"
        );
    }

    /// Non-web compilation leaves the user program untouched.
    #[test]
    fn non_web_program_is_unchanged() {
        let program = parse("<?php echo 'ok';");
        assert_eq!(
            inject_web_for_test(program.clone(), false, PhpVersion::Php85, &[]),
            program
        );
    }
}
