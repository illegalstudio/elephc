//! Purpose:
//! Separates application bootstrap from the per-request web prelude and typed dispatch.
//!
//! Called from:
//! - `crate::pipeline::compile()` before and after name resolution.
//!
//! Key details:
//! - The original top level remains the bootstrap, preserving its PHP global scope.
//! - Portable contracts contain no native API; native calls live in the adapter.
//! - Exception boundaries surround generated callbacks before they enter Rust.
//! - Request environment population follows source/autoload demand; bootstrap keeps its full copy.

use crate::parser::ast::{CType, Program, Stmt, StmtKind};
use crate::synthetic_class::{e_bool, e_call, e_static_call, e_var, extern_fn, function, s_expr};
use super::PhpVersion;

/// Names of the three generated no-argument C-compatible lifecycle callbacks.
pub(crate) const READY: &str = "__elephc_web_application_ready";
pub(crate) const REQUEST: &str = "__elephc_web_application_request";
pub(crate) const SHUTDOWN: &str = "__elephc_web_application_shutdown";
/// Roots the ordinary PHP options update called by the native four-argument adapter.
pub(crate) const CONTEXT_OPTION: &str = "__elephc_web_application_context_option";

/// Ordinary PHP contract shared with interpreter-specific entry points.
pub(crate) const CONTRACT_SOURCE: &str = include_str!("application/contract.php");
/// Native adapter source, also consumed directly by the prelude signature audit.
pub(crate) const ADAPTER_SOURCE: &str = include_str!("application/adapter.php");

#[cfg(test)]
mod tests;

/// Parses only repository-owned ordinary PHP contracts and adapter declarations.
pub(crate) fn declarations() -> Program {
    let mut program = Vec::new();
    for source in [CONTRACT_SOURCE, ADAPTER_SOURCE] {
        let tokens = crate::lexer::tokenize(source).expect("valid application prelude tokens");
        // A repository-owned prelude: it must not record parameter lines over the entry's.
        let parsed = crate::parser::stmt::params::without_recording_param_lines(|| {
            crate::parser::parse(&tokens)
        });
        program.extend(parsed.expect("valid application prelude"));
    }
    program
}

/// Installs declarations and moves request preparation into its own ordinary PHP function.
pub fn inject(
    program: Program,
    version: PhpVersion,
    ini: &[(String, String)],
    inventory: &mut crate::optimize::reachability::PreludeInventory,
    preload: Option<&std::path::Path>,
) -> Program {
    inject_with_autoload_usage(program, version, ini, inventory, preload, false, false)
}

/// Installs application callbacks while retaining environment observers discovered by autoload.
pub(crate) fn inject_with_autoload_usage(
    program: Program,
    version: PhpVersion,
    ini: &[(String, String)],
    inventory: &mut crate::optimize::reachability::PreludeInventory,
    preload: Option<&std::path::Path>,
    autoload_observes_environment: bool,
    autoload_observes_request: bool,
) -> Program {
    crate::compiler_stack::with_compiler_stack(|| inject_on_compiler_stack(
        program,
        version,
        ini,
        inventory,
        preload,
        autoload_observes_environment,
        autoload_observes_request,
    ))
}

/// Performs recursive usage scans with the same compiler stack budget as the request prelude.
fn inject_on_compiler_stack(
    program: Program,
    version: PhpVersion,
    ini: &[(String, String)],
    inventory: &mut crate::optimize::reachability::PreludeInventory,
    preload: Option<&std::path::Path>,
    autoload_observes_environment: bool,
    autoload_observes_request: bool,
) -> Program {
    let program = super::lift_preload_to_startup(program, preload);
    let usage = super::usage::collect_environment(&program);
    let superglobals = super::superglobal_needs(&program, &usage);
    let populate_environment = autoload_observes_environment || superglobals.env;
    let populate_request = autoload_observes_request || superglobals.request;
    let needs_session_handler = usage.references("session_set_save_handler")
        || usage.dynamic_function_call;
    let mut declarations_only = Vec::new();
    let mut prepare = Vec::new();
    let mut web = super::build::web_declarations_with_environment(
        version,
        ini,
        populate_environment,
        populate_request,
    );
    if !needs_session_handler {
        super::drop_session_handlers(&mut web);
    }
    for statement in web {
        if super::is_hoistable_decl(&statement.kind) { declarations_only.push(statement); }
        else { prepare.push(statement); }
    }
    inventory.record_program("web", &declarations_only);
    // The request boundary restores the process environment, which drops the `TZ` the runtime
    // applied for its zone, and an application worker keeps that zone: apply it again.
    prepare.insert(0, s_expr(e_call(
        "date_default_timezone_set",
        vec![e_call("date_default_timezone_get", vec![])],
    )));
    declarations_only.push(function("__elephc_web_prepare_request").body(prepare).build());
    declarations_only.extend(declarations());
    // Application workers prepare a fresh `$_GET`/`$_POST`/`$_COOKIE` for every request, so the
    // filter prelude's raw snapshots and `filter.default` results must be refreshed too. The
    // hook is always declared; its body calls the filter initializer only when that prelude was
    // injected, keeping non-filter applications free of the dependency.
    let filter_hook = if declares_filter_initializer(&program) {
        vec![s_expr(e_call(
            "__elephc_filter_initialize_request",
            vec![e_bool(true)],
        ))]
    } else {
        Vec::new()
    };
    declarations_only.push(
        function("__elephc_web_filter_request_hook")
            .body(filter_hook)
            .build(),
    );
    for name in [
        "elephc_web_application_cache_roots",
        "elephc_web_application_request_begin",
        "elephc_web_application_request_end",
        "elephc_web_application_shutdown_cleanup",
    ] {
        declarations_only.push(extern_fn(name, "elephc_web").returns(CType::Void).build());
    }
    declarations_only.push(extern_fn("elephc_web_application_phase", "elephc_web").returns(CType::Int).build());
    declarations_only.push(extern_fn("elephc_web_application_commit_bootstrap", "elephc_web").returns(CType::Void).build());
    declarations_only.extend(program);
    declarations_only
}

/// Returns whether the injected program declares the filter prelude's request initializer.
///
/// The web prelude is installed before name resolution and after the filter prelude, so the
/// declaration is still a top-level `FunctionDecl` (possibly inside a synthetic or namespace
/// wrapper). The hook must call it on every application request only when it exists.
fn declares_filter_initializer(program: &[Stmt]) -> bool {
    program.iter().any(|stmt| match &stmt.kind {
        StmtKind::FunctionDecl { name, .. } => name == "__elephc_filter_initialize_request",
        StmtKind::Synthetic(stmts) => declares_filter_initializer(stmts),
        _ => false,
    })
}

/// Adds a bootstrap commit and an exception boundary after namespace flattening.
pub fn wrap_bootstrap(program: Program) -> Program {
    let mut declarations = Vec::new();
    let mut executable = Vec::new();
    for statement in program {
        if super::is_hoistable_decl(&statement.kind) { declarations.push(statement); }
        else { executable.push(statement); }
    }
    executable.insert(0, s_expr(e_static_call("Elephc\\Web\\Worker", "beginBootstrap", vec![])));
    executable.insert(0, s_expr(e_call("__elephc_web_application_bootstrap_prepare", vec![])));
    executable.push(s_expr(e_call("elephc_web_application_commit_bootstrap", vec![])));
    executable.push(s_expr(e_static_call("Elephc\\Web\\Worker", "completeBootstrap", vec![])));
    executable.push(s_expr(e_call("elephc_web_application_cache_roots", vec![])));
    let mut wrapper: Stmt = crate::name_resolver::resolve(vec![super::web_wrap_stmt()])
        .expect("global application exception boundary").remove(0);
    let StmtKind::Try { try_body, catches, finally_body } = &mut wrapper.kind else { unreachable!() };
    // The bootstrap has no request epilogue: close here a session it left open.
    *finally_body = Some(vec![
        s_expr(e_call(super::SESSION_SHUTDOWN_FN, vec![])),
        s_expr(e_call(super::SESSION_END_FN, vec![])),
    ]);
    catches[0].body = vec![s_expr(e_call("__elephc_web_application_bootstrap_failure", vec![e_var("__elephc_exc")]))];
    *try_body = executable;
    declarations.push(wrapper);
    declarations
}
