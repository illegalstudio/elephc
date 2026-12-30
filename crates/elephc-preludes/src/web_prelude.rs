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

use elephc_chopper::syntax::parser::ast::{BinOp, Expr, ExprKind, Program, Stmt, StmtKind};
use crate::synthetic_class::{
    e_binop, e_call, e_const, e_int, e_static_prop, s_assign, s_expr, s_if, s_try,
};

use crate::prelude_prune::usage;

// Upstream lifted `PhpVersion` out of this module into `crate::php_version`; the re-export is
// what keeps `elephc_core::php_version::PhpVersion` resolving for `cli`, `pipeline`, `version_prelude`
// and `opcache_prelude`, which all still spell it that way.
pub use elephc_core::php_version::PhpVersion;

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
pub use elephc_core::sapi::sapi_name;

/// The declaration SHAPES, built as AST. This module decides what a `--web` binary KEEPS;
/// `build` spells out what there is to keep.
pub mod build;
mod environment;

/// Detects environment observers in the discarded autoload probe before web injection.
pub fn program_observes_environment(program: &[Stmt]) -> bool {
    environment::is_observable(program, &usage::collect_environment(program))
}

/// Detects `$_REQUEST` observers in the discarded autoload probe before web injection.
pub fn program_observes_request(program: &[Stmt]) -> bool {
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
pub struct SuperglobalNeeds {
    /// Build `$_ENV` from the process environment.
    pub env: bool,
    /// Build `$_REQUEST` by merging `$_GET` and `$_POST`.
    pub request: bool,
}

impl SuperglobalNeeds {
    /// Every superglobal, used where the source cannot be scanned (printing
    /// round-trips, parity gates).
    pub const ALL: Self = Self {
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
pub fn superglobal_needs(program: &[Stmt], usage: &usage::Usage) -> SuperglobalNeeds {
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
/// `finally` closes an active session, which is what makes `session_write_close()` run on the
/// exception path too — `__ElephcSessionState::$shutdown` is the latch a `session_write_close()`
/// in user code clears so it does not run twice.
pub fn web_wrap_stmt() -> Stmt {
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
            Some(vec![s_if(
                e_binop(
                    e_binop(
                        e_call("elephc_web_session_get_status", vec![]),
                        BinOp::StrictEq,
                        e_const("PHP_SESSION_ACTIVE"),
                    ),
                    BinOp::And,
                    e_static_prop("__ElephcSessionState", "shutdown"),
                ),
                vec![s_expr(e_call("session_write_close", vec![]))],
                vec![],
                None,
            )]),
        )]
    })
    .remove(0)
}

/// The synthetic function the `--web` entry stub calls before it starts serving.
pub use elephc_core::builtin_names::PRELOAD_STARTUP_FN;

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
    let label = elephc_core::include_once::include_once_label(path);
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
/// Runs under `elephc_chopper::syntax::compiler_stack::with_compiler_stack` (issue #1149): its usage scan walks the
/// whole program, so an embedder calling it without the CLI driver's wrapper gets the same stack
/// budget.
pub fn inject_if_web(
    program: Program,
    web: bool,
    php_version: PhpVersion,
    ini_overrides: &[(String, String)],
    inventory: &mut elephc_core::prelude_inventory::PreludeInventory,
    preload_path: Option<&std::path::Path>,
) -> Program {
    inject_if_web_with_autoload_usage(
        program, web, php_version, ini_overrides, inventory, preload_path, false, false,
    )
}

/// Injects the web surface while retaining environment use discovered in autoloaded files.
pub fn inject_if_web_with_autoload_usage(
    program: Program,
    web: bool,
    php_version: PhpVersion,
    ini_overrides: &[(String, String)],
    inventory: &mut elephc_core::prelude_inventory::PreludeInventory,
    preload_path: Option<&std::path::Path>,
    autoload_observes_environment: bool,
    autoload_observes_request: bool,
) -> Program {
    elephc_chopper::syntax::compiler_stack::with_compiler_stack(|| {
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
    inventory: &mut elephc_core::prelude_inventory::PreludeInventory,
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
    let needs_callable_session_handler = user_usage.references("session_set_save_handler")
        || user_usage.dynamic_function_call;
    let mut combined = build::web_declarations_with_environment(
        php_version,
        ini_overrides,
        superglobals.env || autoload_observes_environment,
        superglobals.request || autoload_observes_request,
    );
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
pub fn answers_uncaught(body: &[Stmt]) -> bool {
    body.iter().any(|stmt| {
        matches!(&stmt.kind, StmtKind::ExprStmt(Expr { kind: ExprKind::FunctionCall { name, .. }, .. })
            if name.as_str().trim_start_matches('\\').eq_ignore_ascii_case(UNCAUGHT_HANDLER))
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
    let wrapper = elephc_core::hooks::resolve::get()(vec![web_wrap_stmt()])
        .expect("the --web catch-all resolves")
        .remove(0);
    wrap_in_catch_all(program, wrapper)
}

/// Returns true for the heavy legacy callable-handler declarations that ordinary
/// web/session programs do not need. The detector keeps both declarations when
/// user code can reach `session_set_save_handler()` or another dynamic callable
/// surface; otherwise omitting them avoids compiling ten boxed-Mixed callback
/// dispatchers into every `--web` binary.
fn is_callable_session_handler_decl(kind: &StmtKind) -> bool {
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


