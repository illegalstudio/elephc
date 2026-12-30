//! Function-pointer hook slots installed by the root crate at startup.
//!
//! The extracted crates (elephc-preludes, …) call these instead of root modules whose
//! types live in the root crate (checker results, builtin registry entries). The root
//! crate installs every slot once in `registry()` before any compile runs; calling an
//! uninstalled hook panics, which only happens if a new caller forgets registration.

use std::path::Path;
use std::sync::atomic::{AtomicUsize, Ordering};

use elephc_builtin_contract::PhpModule;
use elephc_chopper::syntax::names::Name;
use elephc_chopper::syntax::parser::ast::{Program, Stmt};
use elephc_chopper::syntax::source::SourceMode;
use elephc_chopper::syntax::span::Span;

use crate::builtin_semantics::FunctionSig;
use crate::php_version::PhpVersion;
use crate::errors::CompileError;

macro_rules! hook {
    ($(#[$m:meta])* $name:ident : $ty:ty) => {
        $(#[$m])*
        pub mod $name {
            use super::*;
            static SLOT: AtomicUsize = AtomicUsize::new(0);
            pub fn set(f: $ty) {
                SLOT.store(f as usize, Ordering::Release);
            }
            #[allow(clippy::missing_transmute_annotations)]
            pub fn get() -> $ty {
                let raw = SLOT.load(Ordering::Acquire);
                assert!(raw != 0, concat!("hook `", stringify!($name), "` used before the root crate installed it"));
                unsafe { std::mem::transmute_copy(&(raw as *const () as *const $ty)) }
            }
        }
    };
}

hook! {
    /// `name_resolver::resolve`
    resolve: fn(Program) -> Result<Program, CompileError>
}
hook! {
    /// `name_resolver::resolve_with_additional_global_symbols`
    resolve_with_additional_global_symbols: fn(Program, &[&str], &[&str]) -> Result<Program, CompileError>
}
hook! {
    /// `name_resolver::is_additional_global_symbol`
    is_additional_global_symbol: fn(&Name, &str) -> bool
}
hook! {
    /// `types::builtin_classes::class_names_in_module`
    class_names_in_module: fn(PhpModule) -> &'static [&'static str]
}
hook! {
    /// `types::builtin_classes::is_class_like_in_modules`
    is_class_like_in_modules: fn(&str, &[PhpModule]) -> bool
}
hook! {
    /// `builtins::registry::function_sig`
    builtin_function_sig: fn(&str) -> Option<FunctionSig>
}
hook! {
    /// Whether the builtin `name` takes callback parameters (registry lookup + callback_parameter_indices).
    builtin_callable_takes_callback_params: fn(&str) -> bool
}
hook! {
    /// `types::call_args::plan_call_args`, reduced to its normalized argument list.
    plan_call_args_normalized: fn(&FunctionSig, &[elephc_chopper::syntax::parser::ast::Expr], Span, bool, bool) -> Option<Vec<elephc_chopper::syntax::parser::ast::Expr>>
}

/// Projection of `types::call_args::CallArgPlan` for callers in extracted crates.
pub struct PlannedCallArgs {
    /// Normalized argument list (named/static-spread args resolved into slots).
    pub normalized: Vec<elephc_chopper::syntax::parser::ast::Expr>,
    /// Whether the plan still contains spread arguments.
    pub has_spread: bool,
}
hook! {
    /// `types::call_args::plan_call_args`, projected to normalized args + spread flag.
    plan_call_args_projected: fn(&FunctionSig, &[elephc_chopper::syntax::parser::ast::Expr], Span, bool, bool) -> Option<PlannedCallArgs>
}
hook! {
    /// `types::checker::yield_validation::body_contains_yield`
    body_contains_yield: fn(&[Stmt]) -> bool
}
hook! {
    /// `strict_php::is_enabled`
    strict_php_is_enabled: fn() -> bool
}
hook! {
    /// `strict_php::check_file_with_mode`
    check_file_with_mode: fn(&Program, &str, SourceMode) -> Result<(), CompileError>
}
hook! {
    /// `opcache::directives::parse_ini_quantity`
    parse_ini_quantity: fn(&str) -> (i64, Option<String>)
}
hook! {
    /// `opcache::state::opcache_cache_enabled_with_overrides`
    opcache_cache_enabled_with_overrides: fn(u32, bool, &[(String, String)]) -> bool
}
hook! {
    /// `opcache::rt_status_keys` ABI keys by constant name (e.g. `"RT_STAT_HITS"`).
    rt_status_key: fn(&str) -> i64
}
hook! {
    /// `eval_aot::parse_literal_fragment`
    parse_literal_fragment: fn(&str, bool) -> Option<Program>
}
hook! {
    /// `eval_aot::plan_literal_fragment_with_static_calls(.., |_, _| false).requires_runtime_eval_bridge()`
    plan_literal_fragment_requires_bridge: fn(&str, bool) -> bool
}hook! {
    /// `codegen_support::startup_include_path`
    startup_include_path: fn() -> String
}
hook! {
    /// `codegen_support::startup_max_execution_time`
    startup_max_execution_time: fn() -> String
}
hook! {
    /// `codegen_support::startup_memory_limit_value`
    startup_memory_limit_value: fn(&str) -> Option<usize>
}
hook! {
    /// `codegen_support::startup_assertion_texts`
    startup_assertion_texts: fn() -> [Option<String>; 6]
}
hook! {
    /// `codegen_support::startup_highlight_texts`
    startup_highlight_texts: fn() -> [String; 5]
}
hook! {
    /// `codegen_support::open_basedir_roots`
    open_basedir_roots: fn() -> Option<String>
}
hook! {
    /// `codegen_support::html_errors_enabled`
    html_errors_enabled: fn() -> bool
}

hook! {
    /// `opcache_prelude::detect::program_references`
    program_references: fn(&[Stmt], &str) -> bool
}
hook! {
    /// `opcache_prelude::detect::program_declares`
    program_declares: fn(&[Stmt], &str) -> bool
}
hook! {
    /// `opcache_prelude::detect::program_declares_global`
    program_declares_global: fn(&[Stmt], &str) -> bool
}
hook! {
    /// `opcache_prelude::detect::program_has_bridge_eval`
    program_has_bridge_eval: fn(&[Stmt]) -> bool
}

hook! {
    /// `docblock::apply`
    docblock_apply: fn(Program, &str) -> Program
}
hook! {
    /// `conditional::apply`
    conditional_apply: fn(Program, &std::collections::HashSet<String>) -> Program
}
hook! {
    /// `goto_lowering::lower_program`
    goto_lower_program: fn(Program, &str) -> Result<Program, CompileError>
}
hook! {
    /// `opcache_prelude::env_ini::ini_helper_declarations`
    ini_helper_declarations: fn(PhpVersion, &[(String, String)]) -> Program
}
hook! {
    /// `opcache_prelude::env_ini::env_override_declarations`
    env_override_declarations: fn() -> Program
}
hook! {
    /// pgsql legacy prelude's `walk_program(program, &mut NativeNames)` scan.
    pgsql_native_names_scan: fn(Program) -> Program
}
hook! {
    /// `builtins::registry::lookup` + `callback_parameter_indices`, as parameter indices.
    builtin_callback_param_indices: fn(&str) -> Option<Vec<usize>>
}

hook! {
    /// `opcache_prelude::cli_ini::ini_module_known_declaration`
    ini_module_known_declaration: fn(bool) -> Stmt
}

hook! {
    /// Whether the builtin `name` lowers XML handler-setter arguments.
    builtin_is_xml_handler_setter: fn(&str) -> bool
}

hook! {
    /// `types::checker::builtins::canonical_builtin_function_name`
    canonical_builtin_function_name: fn(&str) -> Option<String>
}

hook! {
    /// `types::checker::builtins::catalog::strict_php_hidden_builtin_for_profile`
    strict_php_hidden_builtin_for_profile: fn(&str, bool) -> bool
}

hook! {
    /// IANA tz database version embedded by the root crate from `shared/tz/version.data`.
    timezone_version_string: fn() -> String
}

hook! {
    /// `pipeline::write_artifact`: staged, symlink-safe artifact write shared by all emitters.
    write_artifact: fn(&Path, &[u8]) -> std::io::Result<()>
}

hook! {
    fold_constant_expression: fn(elephc_chopper::syntax::parser::ast::Expr) -> elephc_chopper::syntax::parser::ast::Expr
}

hook! {
    float_key_is_silent: fn(f64) -> bool
}

hook! { strict_php_hidden_builtin: fn(&str) -> bool }
hook! { is_php_visible_builtin_function_for_profile: fn(&str, bool) -> bool }
hook! { is_php_visible_builtin_function_for_target: fn(&str, bool, elephc_core::platform::Target) -> bool }

hook! { fold_block: fn(Vec<elephc_chopper::syntax::parser::ast::Stmt>) -> Vec<elephc_chopper::syntax::parser::ast::Stmt> }
hook! {
    try_prune_match_expr: fn(
        elephc_chopper::syntax::parser::ast::Expr,
        Vec<(Vec<elephc_chopper::syntax::parser::ast::Expr>, elephc_chopper::syntax::parser::ast::Expr)>,
        Option<Box<elephc_chopper::syntax::parser::ast::Expr>>,
    ) -> elephc_chopper::syntax::parser::ast::ExprKind
}
hook! { fold_callable_body: fn(Vec<elephc_chopper::syntax::parser::ast::Stmt>, Vec<&str>) -> Vec<elephc_chopper::syntax::parser::ast::Stmt> }
hook! { builtin_registry_lookup_exists: fn(&str) -> bool }

hook! { fold_stmt: fn(elephc_chopper::syntax::parser::ast::Stmt) -> elephc_chopper::syntax::parser::ast::Stmt }
hook! {
    namespace_fallback_resolve_call: fn(
        &elephc_chopper::syntax::names::Name,
        &[elephc_chopper::syntax::parser::ast::Expr],
        elephc_chopper::syntax::span::Span,
    ) -> Option<elephc_chopper::syntax::parser::ast::Expr>
}
hook! { namespace_fallback_resolve_name: fn(elephc_chopper::syntax::names::Name) -> elephc_chopper::syntax::names::Name }
hook! { active_fold_target: fn() -> Option<elephc_core::platform::Target> }
hook! { active_fold_user_function_exists: fn(&str) -> bool }
hook! { active_target_guard_condition: fn() -> bool }

hook! {
    phpext_signature_validate: fn(
        &str,
        &elephc_core::builtin_semantics::FunctionSig,
        elephc_chopper::syntax::span::Span,
    ) -> Result<(), elephc_core::errors::CompileError>
}

hook! {
    builtin_classes_has_native_dimensions: fn(
        &str,
        &std::collections::HashMap<String, crate::class_schema::ClassInfo>,
    ) -> bool
}

hook! { compiler_only_builtin: fn(&str) -> bool }
hook! { builtin_registry_first_class_callable_sig: fn(&str) -> Option<crate::builtin_semantics::FunctionSig> }
hook! { builtin_registry_function_sig: fn(&str) -> Option<crate::builtin_semantics::FunctionSig> }
hook! { builtin_result_is_proven_independent: fn(&str) -> bool }

hook! { builtin_lookup_or_callback_param: fn(&str) -> bool }

hook! { phpext_abi_header: fn() -> &'static str }
hook! { phpext_macros_header: fn() -> &'static str }
hook! { phpext_header_names: fn() -> &'static str }

/// Defaults to a no-op: tools that link the library crates without the root crate
/// (examples, `gen_builtins`) have no prelude hooks to install, and the root binary
/// installs the real ones before compiling.
pub mod install_prelude_hooks {
    use super::*;
    fn noop() {}
    static SLOT: AtomicUsize = AtomicUsize::new(0);
    pub fn set(f: fn()) {
        SLOT.store(f as usize, Ordering::Release);
    }
    pub fn get() -> fn() {
        let raw = SLOT.load(Ordering::Acquire);
        if raw == 0 {
            return noop;
        }
        unsafe { std::mem::transmute_copy(&(raw as *const () as *const fn())) }
    }
}
