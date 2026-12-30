//! Compiler-injected PHP preludes and their AST builder helpers.

pub mod builtin_type_bodies;
pub mod bcmath_prelude;
pub mod pgsql_legacy_names;
pub mod core_prelude;
pub mod curl_prelude;
pub mod dom_html_prelude;
pub mod ffi_prelude;
pub mod fileinfo_prelude;
pub mod filter_prelude;
pub mod ftp_prelude;
pub mod gmp_prelude;
pub mod hash_prelude;
pub mod image_prelude;
pub mod intl;
pub mod list_id_prelude;
pub mod mysqli_prelude;
pub mod password_prelude;
pub mod pdo_prelude;
pub mod pgsql_prelude;
pub mod prelude_detect;
pub mod php_profile;
pub mod prelude_build;
pub mod builtin_class_probe;
pub mod prelude_prune;
pub mod resolve_memo;
pub mod proc_prelude;
pub mod random_prelude;
pub mod readline_prelude;
pub mod simplexml_prelude;
pub mod sodium_prelude;
pub mod source;
pub mod superglobals;
pub mod synthetic_class;
pub mod sysv_prelude;
pub mod testing_prelude;
pub mod tidy_prelude;
pub mod tz_prelude;
pub mod uri_prelude;
pub mod var_export_prelude;
pub mod web_prelude;
pub mod xml_prelude;
pub mod zip_prelude;
pub mod apm_prelude;
pub mod locale_prelude;
pub mod object_cast_prelude;
pub mod pack_prelude;
pub mod parse_str_prelude;
pub mod pcre_prelude;
pub mod shared_ini_prelude;
pub mod tokenizer_prelude;
pub mod version_prelude;

#[cfg(test)]
pub fn install_test_hooks() {
    use elephc_core::hooks::*;
    builtin_callable_takes_callback_params::set(|name| {
        elephc_builtin_contract::contracts()
            .iter()
            .find(|c| c.name == name)
            .is_some_and(|c| !c.callback_parameter_names().is_empty())
    });
    strict_php_is_enabled::set(|| false);
    plan_literal_fragment_requires_bridge::set(|_, _| false);
}

#[cfg(test)]
#[ctor::ctor]
fn install_test_hook_stubs() {
    use elephc_core::hooks;
    hooks::body_contains_yield::set(|_| false);
    hooks::builtin_callable_takes_callback_params::set(|_| false);
    hooks::builtin_callback_param_indices::set(|_| None);
    hooks::builtin_function_sig::set(|_| None);
    hooks::builtin_is_xml_handler_setter::set(|_| false);
    hooks::check_file_with_mode::set(|_, _, _| Ok(()));
    hooks::class_names_in_module::set(|_| &[]);
    hooks::conditional_apply::set(|p, _| p);
    hooks::docblock_apply::set(|p, _| p);
    hooks::env_override_declarations::set(elephc_chopper::syntax::parser::ast::Program::default);
    hooks::goto_lower_program::set(|p, _| Ok(p));
    hooks::html_errors_enabled::set(|| false);
    hooks::ini_helper_declarations::set(|_, _| elephc_chopper::syntax::parser::ast::Program::default());
    hooks::ini_module_known_declaration::set(|_| elephc_chopper::syntax::parser::ast::Stmt::new(elephc_chopper::syntax::parser::ast::StmtKind::Echo(elephc_chopper::syntax::parser::ast::Expr::new(elephc_chopper::syntax::parser::ast::ExprKind::IntLiteral(0), elephc_chopper::syntax::span::Span::new(0, 0))), elephc_chopper::syntax::span::Span::new(0, 0)));
    hooks::is_additional_global_symbol::set(|_, _| false);
    hooks::is_class_like_in_modules::set(|_, _| false);
    hooks::open_basedir_roots::set(|| None);
    hooks::parse_ini_quantity::set(|_| (0, None));
    hooks::parse_literal_fragment::set(|_, _| None);
    hooks::pgsql_native_names_scan::set(|p| p);
    hooks::plan_call_args_normalized::set(|_, _, _, _, _| None);
    hooks::plan_literal_fragment_requires_bridge::set(|_, _| false);
    hooks::program_declares::set(|_, _| false);
    hooks::program_declares_global::set(|_, _| false);
    hooks::program_references::set(|_, _| false);
    hooks::resolve::set(|p| Ok(p));
    hooks::resolve_with_additional_global_symbols::set(|p, _, _| Ok(p));
    hooks::rt_status_key::set(|_| 0);
    hooks::startup_assertion_texts::set(|| [None, None, None, None, None, None]);
    hooks::startup_highlight_texts::set(|| Default::default());
    hooks::startup_include_path::set(String::new);
    hooks::startup_max_execution_time::set(String::new);
    hooks::startup_memory_limit_value::set(|_| None);
    hooks::strict_php_is_enabled::set(|| false);
}
