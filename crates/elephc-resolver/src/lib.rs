//! Name resolution: the pass between parsing and type checking that resolves
//! symbols, discovers declarations and tracks namespace state.

pub mod checker_access;
pub mod assertions;
pub mod builtin_spl_classes;
pub mod array_literals;
pub mod deferred_defaults;
pub mod fold;
pub mod hydration;
pub mod types_traits;
pub mod autoload;
pub mod eval_aot;
pub mod generics;
pub mod name_resolver;
pub mod opcache_prelude;
pub mod resolver;
pub mod uri_prelude_reflection;

#[cfg(test)]
#[ctor::ctor]
fn install_test_hook_stubs() {
    use elephc_core::hooks;
    hooks::fold_constant_expression::set(|e| e);
    hooks::float_key_is_silent::set(|_| false);
    hooks::strict_php_hidden_builtin::set(|_| false);
    hooks::is_php_visible_builtin_function_for_profile::set(|_, _| true);
    hooks::is_php_visible_builtin_function_for_target::set(|_, _, _| true);
    hooks::fold_callable_body::set(|body, _| body);
    hooks::builtin_registry_lookup_exists::set(|_| false);
    hooks::fold_stmt::set(|s| s);
    hooks::namespace_fallback_resolve_call::set(|_, _, _| None);
    hooks::namespace_fallback_resolve_name::set(|n| n);
    hooks::active_fold_target::set(|| None);
    hooks::active_fold_user_function_exists::set(|_| false);
    hooks::active_target_guard_condition::set(|| false);
    hooks::canonical_builtin_function_name::set(|_| None);
    hooks::strict_php_hidden_builtin_for_profile::set(|_, _| false);
    hooks::timezone_version_string::set(String::new);
}
