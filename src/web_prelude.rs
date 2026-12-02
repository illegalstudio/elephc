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

use std::path::Path;

use crate::parser::ast::{BinOp, Expr, ExprKind, Program, Stmt, StmtKind};
use crate::synthetic_class::{
    e_binop, e_bool, e_call, e_closure_call, e_const, e_int, e_not, e_null,
    e_static_prop, e_var, s_assign, s_expr, s_if, s_try,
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
/// Why this matters more than cosmetics: application code can gate on `PHP_SAPI === 'cli'` to
/// decide whether it is in a console or a request. Reporting `cli` under `--web` would put every library on the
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

/// Detects environment observers in the discarded autoload probe before web injection.
#[allow(dead_code)]
pub(crate) fn program_observes_environment(program: &[Stmt]) -> bool {
    environment::is_observable(program, &usage::collect_environment(program))
}

/// The autoload probe group for a closure that observes the process environment.
pub(crate) const ENVIRONMENT_GROUP: &str = "web_environment";
/// The autoload probe group for a closure that observes `$_REQUEST`.
pub(crate) const REQUEST_GROUP: &str = "web_request";
/// The autoload probe group for a closure that can register an exception handler.
pub(crate) const EXCEPTION_HANDLER_GROUP: &str = "web_exception_handler";

/// The web groups an autoload closure needs, from ONE usage scan shared by both detectors.
pub(crate) fn autoloaded_web_groups(program: &[Stmt]) -> impl Iterator<Item = &'static str> {
    let usage = usage::collect_environment(program);
    [
        (environment::is_observable(program, &usage), ENVIRONMENT_GROUP),
        (request_is_observable(program, &usage), REQUEST_GROUP),
        (may_register_exception_handler(program, &usage), EXCEPTION_HANDLER_GROUP),
    ]
    .into_iter()
    .filter_map(|(found, group)| found.then_some(group))
}

/// Whether `program` can register a handler with `set_exception_handler()`: it names the function
/// (a call or a callable string), or it calls something this walk cannot name (`$f()`, an unknown
/// callable, `eval`, a computed include).
///
/// A program that cannot gets the catch-all without the handler call, which is not just shorter:
/// calling the handler is `$handler($exc)` on a mixed value, and that resolves callable strings,
/// which keeps every function of the program reachable by name.
fn may_register_exception_handler(program: &[Stmt], usage: &usage::Usage) -> bool {
    const NAME: &str = "set_exception_handler";
    usage.references(NAME)
        || usage.literals.contains(NAME)
        || usage.dynamic_function_call
        || usage.opaque_eval
        || usage.includes_runtime_php
        || usage.references("eval")
        || (usage.callable_names.has_unknown_target() && usage::has_reachable_unknown_callable(program, usage))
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
    // The parser rewrites `$GLOBALS['_REQUEST']` to its global alias and a whole-array `$GLOBALS`
    // read to the globals snapshot call, so both spellings count as observing it.
    let observed = |name: &str| usage.variables.contains(name) || usage.storage_variables.contains(name);
    ["_REQUEST", "GLOBALS"]
        .iter()
        .any(|name| observed(name) || observed(&crate::globals_array::alias_name(name)))
        || ["eval", "get_defined_vars", "compact", crate::globals_array::SNAPSHOT_FUNCTION]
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
/// `finally` first drains the `register_shutdown_function()` registry — PHP runs those callbacks
/// after the script body on the success AND the exception path — and then closes an active
/// session, which is what makes `session_write_close()` run on the exception path too.
/// `__ElephcSessionState::$shutdown` is the latch a `session_write_close()` in user code clears
/// so it does not run twice.
///
/// It is NOT the only place in a request that qualifies, and believing that was a hole: a handler
/// that calls `exit()` never reaches this `finally` at all — `lower_exit`'s `--web` arm jumps
/// straight to the handler epilogue, exactly as the CLI arm jumps to the exit syscall. The
/// shutdown drain is therefore ALSO emitted at `lower_exit`, which closes that half; the
/// `session_write_close()` half below is still skipped by an `exit()` and is an open gap.
///
/// The drain is spelled as the nullary `__elephc_shutdown_run()` rather than
/// `__elephc_shutdown_function_state(null, [], 2)` because codegen has to call the same entry by
/// symbol, with no arguments to marshal. Calling it from here is also what keeps it REACHABLE
/// under `--web`, where nothing forces its group.
pub(crate) fn web_wrap_stmt() -> Stmt {
    web_wrap_stmt_for(true)
}

/// [`web_wrap_stmt`], with the registered-handler call only when `dispatch_handler` (see
/// [`uncaught_dispatch`]).
fn web_wrap_stmt_for(dispatch_handler: bool) -> Stmt {
    crate::synthetic_class::internal_declarations(|| {
        vec![s_try(
            vec![s_assign("__elephc_wrap", e_int(0))],
            vec![(
                vec!["\\Throwable"],
                Some(crate::apm_prelude::WEB_CATCH_VAR),
                uncaught_dispatch(dispatch_handler),
            )],
            Some(request_end()),
        )]
    })
    .into_iter()
    .next()
    .expect("the wrapper is one statement")
}

/// What the catch-all does with an uncaught Throwable, as PHP does at the end of a script: a
/// handler registered with `set_exception_handler()` receives it and the response stands
/// (`php -S` answers 200 with whatever the handler printed); with none, or when the handler
/// throws in turn, the response becomes a 500 (`elephc_web_handle_uncaught_exception`).
///
/// Names are spelled fully qualified because the namespaced wrap places this inside the
/// program's own namespaces.
///
/// Without `dispatch_handler` (a program that cannot register a handler, see
/// `may_register_exception_handler`) there is no handler to call: it is the 500 alone.
fn uncaught_dispatch(dispatch_handler: bool) -> Vec<Stmt> {
    let fail = || s_expr(e_call("\\elephc_web_handle_uncaught_exception", vec![]));
    if !dispatch_handler {
        return vec![fail()];
    }
    vec![
        s_assign("__elephc_exc_handler", e_call("\\set_exception_handler", vec![e_null()])),
        s_if(
            e_binop(e_var("__elephc_exc_handler"), BinOp::StrictNotEq, e_null()),
            vec![s_try(
                vec![s_expr(e_closure_call("__elephc_exc_handler", vec![e_var("__elephc_exc")]))],
                vec![(vec!["\\Throwable"], Some("__elephc_exc"), vec![fail()])],
                None,
            )],
            vec![],
            Some(vec![fail()]),
        ),
    ]
}

/// What runs once the handler body is done, on the success and the exception path alike: the
/// `register_shutdown_function()` drain, then an active session's write-close.
fn request_end() -> Vec<Stmt> {
    vec![
        s_expr(e_call(&format!("\\{}", crate::names::SHUTDOWN_RUN_FUNCTION), vec![])),
        s_if(
            e_binop(
                e_binop(
                    e_call("\\elephc_web_session_get_status", vec![]),
                    BinOp::StrictEq,
                    e_const("\\PHP_SESSION_ACTIVE"),
                ),
                BinOp::And,
                e_static_prop("\\__ElephcSessionState", "shutdown"),
            ),
            vec![s_expr(e_call("\\session_write_close", vec![]))],
            vec![],
            None,
        ),
    ]
}

/// The catch-all for a namespaced program, which cannot be hoisted the way a flat one is: a
/// `namespace X;` or `namespace X { … }` scopes the declarations after it, so moving them out of
/// their place would leave them in the wrong namespace. Instead every run of executable
/// statements is wrapped where it stands, in its own namespace. A run after an uncaught
/// Throwable is skipped (PHP ends the script there), and the request end runs once, last.
fn wrap_namespaced_program(program: Program, dispatch_handler: bool) -> Program {
    crate::synthetic_class::internal_declarations(|| {
        // The web prelude's own statements already precede the program's first `namespace`.
        let mut wrapped = vec![s_assign(ABORTED_FLAG, e_bool(false))];
        wrapped.extend(wrap_runs_in_place(program, dispatch_handler));
        wrapped.extend(request_end());
        wrapped
    })
}

/// Set once an uncaught Throwable has been dispatched, so the later runs are skipped.
const ABORTED_FLAG: &str = "__elephc_aborted";

/// Set while a wrapped run executes; still set in the run's `finally` only when a top-level
/// `return` left the handler from inside it.
const RUN_OPEN_FLAG: &str = "__elephc_run_open";

/// Wraps each maximal run of executable statements of `body` in a guarded catch-all `try`,
/// leaving declarations, imports and namespace statements in place.
fn wrap_runs_in_place(body: Program, dispatch_handler: bool) -> Program {
    let mut out = Vec::with_capacity(body.len());
    let mut run: Program = Vec::new();
    let flush = |out: &mut Program, run: &mut Program| {
        if run.is_empty() {
            return;
        }
        // A top-level `return` in the run leaves the handler before the trailing request end,
        // so the run's `finally` runs it then: the open flag is cleared only when the run falls
        // through or throws, and both of those reach the trailing request end instead.
        let mut try_body = std::mem::take(run);
        try_body.push(s_assign(RUN_OPEN_FLAG, e_bool(false)));
        let mut catch_body = vec![
            s_assign(RUN_OPEN_FLAG, e_bool(false)),
            s_assign(ABORTED_FLAG, e_bool(true)),
        ];
        catch_body.extend(uncaught_dispatch(dispatch_handler));
        let left_by_return = vec![s_if(e_var(RUN_OPEN_FLAG), request_end(), vec![], None)];
        out.push(s_if(
            e_not(e_var(ABORTED_FLAG)),
            vec![
                s_assign(RUN_OPEN_FLAG, e_bool(true)),
                s_try(
                    try_body,
                    vec![(vec!["\\Throwable"], Some("__elephc_exc"), catch_body)],
                    Some(left_by_return),
                ),
            ],
            vec![],
            None,
        ));
    };
    for mut stmt in body {
        match &mut stmt.kind {
            StmtKind::NamespaceBlock { body, .. } => {
                flush(&mut out, &mut run);
                *body = wrap_runs_in_place(std::mem::take(body), dispatch_handler);
                out.push(stmt);
            }
            kind if is_hoistable_decl(kind)
                || matches!(
                    kind,
                    StmtKind::NamespaceDecl { .. }
                        | StmtKind::UseDecl { .. }
                        | StmtKind::ConstDecl { .. }
                        | StmtKind::FunctionVariantGroup { .. }
                        | StmtKind::FunctionVariantMark { .. }
                        | StmtKind::ClassLikeActivate { .. }
                ) =>
            {
                flush(&mut out, &mut run);
                out.push(stmt);
            }
            _ => run.push(stmt),
        }
    }
    flush(&mut out, &mut run);
    out
}

/// The synthetic function the `--web` entry stub calls before it starts serving.
pub const PRELOAD_STARTUP_FN: &str = "__elephc_opcache_run_preload";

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
/// Matched by the guard's canonical source path, not by position, so a `require_once` the user
/// happened to write first cannot be mistaken for the preload.
fn lift_preload_to_startup(
    program: Program,
    preload_path: Option<&std::path::Path>,
) -> Program {
    let Some(path) = preload_path else {
        return program;
    };
    // The guard is keyed by the canonical source path of the included file (ours dropped the
    // hashed `include_once_label`), so the preload is matched by that path.
    let canonical = crate::source::canonical(&path).unwrap_or_else(|_| path.to_path_buf());
    let mut program = program;
    let preload = program
        .iter_mut()
        .find_map(|statement| take_preload_boundary(statement, &canonical));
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
fn take_preload_boundary(statement: &mut Stmt, preload: &std::path::Path) -> Option<Stmt> {
    let span = statement.span;
    match &mut statement.kind {
        StmtKind::IncludeOnceGuard { source_path: found, .. } if found.as_path() == preload => {
            Some(std::mem::replace(
                statement,
                Stmt::new(StmtKind::Synthetic(Vec::new()), span),
            ))
        }
        StmtKind::NamespaceBlock { body, .. }
        | StmtKind::IncludeOnceGuard { body, .. }
        | StmtKind::Synthetic(body) => body
            .iter_mut()
            .find_map(|nested| take_preload_boundary(nested, preload)),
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
    entry_path: &Path,
    inventory: &mut crate::optimize::reachability::PreludeInventory,
    preload_path: Option<&std::path::Path>,
) -> Program {
    inject_if_web_with_autoload_usage(
        program, web, php_version, ini_overrides, entry_path, inventory, preload_path,
        AutoloadedWebUsage::default(),
    )
}

/// What the autoload probe found in files the program loads, which the web injection cannot see
/// (see `autoloaded_web_groups`).
#[derive(Clone, Copy, Default)]
pub(crate) struct AutoloadedWebUsage {
    pub(crate) observes_environment: bool,
    pub(crate) observes_request: bool,
    pub(crate) registers_exception_handler: bool,
}

/// Injects the web surface while retaining what autoloaded files use.
pub(crate) fn inject_if_web_with_autoload_usage(
    program: Program,
    web: bool,
    php_version: PhpVersion,
    ini_overrides: &[(String, String)],
    entry_path: &Path,
    inventory: &mut crate::optimize::reachability::PreludeInventory,
    preload_path: Option<&std::path::Path>,
    autoloaded: AutoloadedWebUsage,
) -> Program {
    crate::compiler_stack::with_compiler_stack(|| {
        inject_if_web_on_compiler_stack(
            program,
            web,
            php_version,
            ini_overrides,
            entry_path,
            inventory,
            preload_path,
            autoloaded,
        )
    })
}

/// The body of [`inject_if_web`], run on the stack `with_compiler_stack` sized.
fn inject_if_web_on_compiler_stack(
    program: Program,
    web: bool,
    php_version: PhpVersion,
    ini_overrides: &[(String, String)],
    entry_path: &Path,
    inventory: &mut crate::optimize::reachability::PreludeInventory,
    preload_path: Option<&std::path::Path>,
    autoloaded: AutoloadedWebUsage,
) -> Program {
    if !web {
        return program;
    }
    // A program that declares one of the SHARED error-handling names for itself loses that
    // declaration to the prelude's, which is what php does and what elephc already does for a
    // registry builtin. `if (!function_exists('trigger_error')) { function trigger_error(…) }`
    // is ordinary library code: php never takes the branch, but elephc EMITS the guarded body
    // as a symbol anyway, and this prelude declaring the same name failed the link with
    // `duplicate symbol '_fn_trigger_u_error'`. See
    // `error_handling_prelude::without_shadowing_declarations` for why the prelude has to be
    // the side that wins. Scoped to that module's own names — the session and `ini_*` surface
    // below carries the identical hazard and is deliberately left as it was.
    let program = crate::error_handling_prelude::without_shadowing_declarations(program);
    let program = lift_preload_to_startup(program, preload_path);
    let user_usage = usage::collect_environment(&program);
    let superglobals = superglobal_needs(&program, &user_usage);
    let needs_callable_session_handler = user_usage.references("session_set_save_handler")
        || user_usage.dynamic_function_call;
    let dispatch_handler =
        autoloaded.registers_exception_handler || may_register_exception_handler(&program, &user_usage);
    let combined = build::web_declarations_with_environment(
        php_version,
        ini_overrides,
        superglobals.env || autoloaded.observes_environment,
        superglobals.request || autoloaded.observes_request,
    );
    // `$_SERVER['SCRIPT_FILENAME'] / ['DOCUMENT_ROOT'] / ['SCRIPT_NAME'] / ['PHP_SELF']` and
    // `trigger_error()`'s handler call are built with `__FILE__` / `__DIR__` / `__LINE__`, and
    // they are introduced AFTER the per-file magic-constant pass has already run, so nothing
    // else would ever resolve them. They are resolved here against the entry file.
    let mut combined = crate::magic_constants::substitute_file_constants(combined, entry_path);
    if !needs_callable_session_handler {
        combined.retain(|stmt| !is_callable_session_handler_decl(&stmt.kind));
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
    crate::error_handling_prelude::record_internal_callable_drain(inventory, "web");
    combined.extend(program);

    // The catch-all try wrap below reorders the top level (declarations hoisted
    // out, executables wrapped). That reordering is unsafe across namespace
    // boundaries: a `namespace X;` / `namespace X { … }` would be separated from
    // the declarations it scopes, leaving them in the wrong namespace. A
    // namespaced program — a framework's `App\…` classes, or the PDO prelude's `Pdo\…` ones —
    // has each run of executable statements wrapped where it stands instead
    // (`wrap_namespaced_program`). Skipping the wrap left an uncaught Throwable to the
    // process-level path, which ends in `exit`: the response was lost and the worker died.
    // `wrap_resolved_catch_all` wraps what this left unwrapped once the name resolver has
    // flattened the namespaces.
    if combined.iter().any(|s| {
        matches!(
            s.kind,
            StmtKind::NamespaceDecl { .. } | StmtKind::NamespaceBlock { .. }
        )
    }) {
        return wrap_namespaced_program(combined, dispatch_handler);
    }
    wrap_in_catch_all(combined, web_wrap_stmt_for(dispatch_handler))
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
/// The call is a statement of the body, or, when the catch first offers the exception to a
/// handler registered with `set_exception_handler()` (`uncaught_dispatch`), one of the
/// branches of the `if` that decides it.
pub(crate) fn answers_uncaught(body: &[Stmt]) -> bool {
    body.iter().any(|stmt| match &stmt.kind {
        StmtKind::ExprStmt(Expr { kind: ExprKind::FunctionCall { name, .. }, .. }) => {
            name.as_str().trim_start_matches('\\').eq_ignore_ascii_case(UNCAUGHT_HANDLER)
        }
        StmtKind::If { then_body, elseif_clauses, else_body, .. } => {
            answers_uncaught(then_body)
                || elseif_clauses.iter().any(|(_, body)| answers_uncaught(body))
                || else_body.as_deref().is_some_and(answers_uncaught)
        }
        _ => false,
    })
}

/// Whether a resolved program's top level already runs inside a catch-all.
///
/// A namespaced program the injection already wrapped run by run (`wrap_namespaced_program`)
/// has the `try` inside a guard `if` instead of at the top level.
fn has_catch_all(program: &[Stmt]) -> bool {
    program.iter().any(|stmt| match &stmt.kind {
        StmtKind::Try { catches, .. } => {
            catches.iter().any(|clause| answers_uncaught(&clause.body))
        }
        StmtKind::If { then_body, .. } => has_catch_all(then_body),
        _ => false,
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

/// Returns true for the heavy legacy callable-handler declarations that ordinary
/// web/session programs do not need. The detector keeps both declarations when
/// user code can reach `session_set_save_handler()` or another dynamic callable
/// surface; otherwise omitting them avoids compiling ten boxed-Mixed callback
/// dispatchers into every `--web` binary.
pub(crate) fn is_callable_session_handler_decl(kind: &StmtKind) -> bool {
    match kind {
        StmtKind::ClassDecl { name, .. } => name == "__ElephcCallableSessionHandler",
        StmtKind::FunctionDecl { name, .. } => {
            name.eq_ignore_ascii_case("session_set_save_handler")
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

    /// The catch-all calls a registered exception handler only when the program can register
    /// one, flat or namespaced. Calling it is a call on a mixed value, which keeps every
    /// function reachable by name (`test_cli_web_prunes_unused_session_surface_from_assembly`
    /// went red when the call was unconditional), and the autoloaded half arrives as a flag.
    #[test]
    fn catch_all_calls_the_exception_handler_only_when_one_can_be_registered() {
        let calls_handler = |source: &str, autoloaded: AutoloadedWebUsage| {
            let injected = inject_if_web_with_autoload_usage(
                parse(source),
                true,
                PhpVersion::Php85,
                &[],
                Path::new("index.php"),
                &mut Default::default(),
                None,
                autoloaded,
            );
            usage::collect(&injected).references("set_exception_handler")
        };
        let none = AutoloadedWebUsage::default();
        let registering = AutoloadedWebUsage { registers_exception_handler: true, ..none };
        for (source, autoloaded, expected) in [
            ("<?php echo 'ok';", none, false),
            ("<?php namespace App; echo 'ok';", none, false),
            ("<?php echo 'ok';", registering, true),
            ("<?php namespace App; echo 'ok';", registering, true),
            ("<?php set_exception_handler(fn($e) => print('h'));", none, true),
            ("<?php namespace App; \\set_exception_handler('h'); function h($e) {}", none, true),
            ("<?php $f = $argv[1]; $f();", none, true),
        ] {
            assert_eq!(calls_handler(source, autoloaded), expected, "{source}");
        }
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
            Path::new("index.php"),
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
    /// `session_write_close`, which the catch-all wrapper calls from a `finally`. The entry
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
