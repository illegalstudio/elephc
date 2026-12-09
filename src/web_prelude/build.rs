//! Purpose:
//! Builds the `--web` prelude's declarations as AST — the SAPI surface a `--web` binary gets
//! before its own statements: the superglobals, the session engine and its handler interfaces,
//! the header/cookie API, and the `ini_*` dispatchers. It replaces the PHP source this module
//! used to splice strings into.
//!
//! Called from:
//! - `crate::web_prelude::inject_if_web`, which prunes what the program cannot reach and wraps
//!   the result in the catch-all `try`.
//! - `crate::web_prelude::application::inject_on_compiler_stack` for per-request preparation.
//!
//! Key details:
//! - Each helper below is one declaration of the former `WEB_PRELUDE_SRC`, transcribed from its
//!   own parse and checked against it node for node before the text was deleted. The
//!   `web_declarations_with_environment` builder preserves source order for executable BOOTSTRAP
//!   statements interleaved with the declarations (they populate the superglobals and may start
//!   the session, and they run where they sit).
//! - THE THREE `__PLACEHOLDER__` SLOTS ARE NOW PARAMETERS. `__ELEPHC_PHP_VERSION_ID__` is an
//!   argument to `decl_fn_elephc_php_version_id`; `__ELEPHC_OPCACHE_INI_HELPERS__` and
//!   `__ELEPHC_INI_MODULE_KNOWN__` are calls into `crate::opcache_prelude`, which returns
//!   declarations rather than text. That is the whole reason web and opcache had to be converted
//!   together: web spliced PHP that opcache GENERATED, so neither could stop producing text
//!   while the other still consumed it.
//! - A `--web` binary OWNS the `ELEPHC_INI_*` environment block and the `opcache.*` INI helpers;
//!   `opcache_prelude::inject_if_used` deliberately does not emit them when `web` is true,
//!   because two copies would be a redeclaration.

use crate::opcache_prelude;
use crate::parser::ast::{BinOp, CType, CastType, Expr, ExprKind, MagicConstant, Program, Stmt,
    TypeExpr};
use crate::span::Span;
use crate::synthetic_class::{class, e_array, e_array_assoc, e_binop, e_bool, e_call, e_cast,
    e_const, e_index, e_instance_of, e_int, e_method_call, e_new, e_not, e_null,
    e_post_inc, e_static_prop, e_str, e_suppress, e_ternary, e_this, e_this_prop, e_var,
    extern_fn, function, interface, internal_declarations, method, s_array_assign, s_assign,
    s_continue, s_do_while, s_expr, s_for, s_foreach, s_global, s_if, s_prop_assign, s_return,
    s_return_void, s_static_prop_array_assign, s_static_prop_assign, s_throw, t_array, t_class,
    t_mixed, t_nullable, t_ptr, t_union
};
use crate::web_prelude::PhpVersion;

/// `__FILE__` — the MAGIC-CONSTANT node, not a string literal.
///
/// `web_prelude::inject_if_web` runs `magic_constants::substitute_file_constants` over the built
/// program, so this resolves against the entry file exactly as the PHP form's `__FILE__` did.
/// Spelling a literal here would instead bake in whatever path the BUILDER happened to know,
/// which is the compiler's own working directory rather than the script's.
fn e_magic_file() -> Expr {
    Expr::new(ExprKind::MagicConstant(MagicConstant::File), Span::dummy())
}

/// `__DIR__` — the magic-constant node; see `e_magic_file` for why it is not a literal.
fn e_magic_dir() -> Expr {
    Expr::new(ExprKind::MagicConstant(MagicConstant::Dir), Span::dummy())
}

// `__LINE__` had a helper here too; its only caller was `trigger_error()`, which moved to
// `crate::error_handling_prelude` along with the rest of the error surface and took its copy
// with it.

/// Returns true for a session option PHP still accepts while upload progress is on.
///
/// PHP 8.5.13 only guards the handlers registered by `ext/session/session.c`.
/// `session.trans_sid_tags` and `session.trans_sid_hosts` live in url_scanner and are
/// accepted unchanged, so the runtime state guard must exclude them. `prefix` is empty
/// for `session_start()` option keys and `"session."` for `ini_set()` names.
fn not_url_scanner_trans_sid_option(name: &str, prefix: &str) -> Expr {
    e_binop(
        e_binop(
            e_var(name),
            BinOp::StrictNotEq,
            e_str(&format!("{prefix}trans_sid_tags")),
        ),
        BinOp::And,
        e_binop(
            e_var(name),
            BinOp::StrictNotEq,
            e_str(&format!("{prefix}trans_sid_hosts")),
        ),
    )
}

/// `elephc_web_method` — transcribed from the PHP form.
fn decl_extern_elephc_web_method() -> Stmt {
    extern_fn("elephc_web_method", "elephc_web")
        .returns(CType::Str)
        .build()
}

/// `elephc_web_uri` — transcribed from the PHP form.
fn decl_extern_elephc_web_uri() -> Stmt {
    extern_fn("elephc_web_uri", "elephc_web")
        .returns(CType::Str)
        .build()
}

/// `elephc_web_path` — transcribed from the PHP form.
fn decl_extern_elephc_web_path() -> Stmt {
    extern_fn("elephc_web_path", "elephc_web")
        .returns(CType::Str)
        .build()
}

/// `elephc_web_query_string` — transcribed from the PHP form.
fn decl_extern_elephc_web_query_string() -> Stmt {
    extern_fn("elephc_web_query_string", "elephc_web")
        .returns(CType::Str)
        .build()
}

/// `elephc_web_header_count` — transcribed from the PHP form.
fn decl_extern_elephc_web_header_count() -> Stmt {
    extern_fn("elephc_web_header_count", "elephc_web")
        .returns(CType::Int)
        .build()
}

/// `elephc_web_header_name` — transcribed from the PHP form.
fn decl_extern_elephc_web_header_name() -> Stmt {
    extern_fn("elephc_web_header_name", "elephc_web")
        .param("i", CType::Int)
        .returns(CType::Str)
        .build()
}

/// `elephc_web_header_value` — transcribed from the PHP form.
fn decl_extern_elephc_web_header_value() -> Stmt {
    extern_fn("elephc_web_header_value", "elephc_web")
        .param("i", CType::Int)
        .returns(CType::Str)
        .build()
}

/// `elephc_web_body_ptr` — transcribed from the PHP form.
fn decl_extern_elephc_web_body_ptr() -> Stmt {
    extern_fn("elephc_web_body_ptr", "elephc_web")
        .returns(CType::Ptr)
        .build()
}

/// `elephc_web_body_len` — transcribed from the PHP form.
fn decl_extern_elephc_web_body_len() -> Stmt {
    extern_fn("elephc_web_body_len", "elephc_web")
        .returns(CType::Int)
        .build()
}

/// `elephc_web_remote_addr` — transcribed from the PHP form.
fn decl_extern_elephc_web_remote_addr() -> Stmt {
    extern_fn("elephc_web_remote_addr", "elephc_web")
        .returns(CType::Str)
        .build()
}

/// `elephc_web_remote_port` — transcribed from the PHP form.
fn decl_extern_elephc_web_remote_port() -> Stmt {
    extern_fn("elephc_web_remote_port", "elephc_web")
        .returns(CType::Int)
        .build()
}

/// `elephc_web_request_scheme` — transcribed from the PHP form.
fn decl_extern_elephc_web_request_scheme() -> Stmt {
    extern_fn("elephc_web_request_scheme", "elephc_web")
        .returns(CType::Str)
        .build()
}

/// `elephc_web_is_https` — transcribed from the PHP form.
fn decl_extern_elephc_web_is_https() -> Stmt {
    extern_fn("elephc_web_is_https", "elephc_web")
        .returns(CType::Int)
        .build()
}

/// `elephc_web_server_addr` — transcribed from the PHP form.
fn decl_extern_elephc_web_server_addr() -> Stmt {
    extern_fn("elephc_web_server_addr", "elephc_web")
        .returns(CType::Str)
        .build()
}

/// `elephc_web_server_port` — transcribed from the PHP form.
fn decl_extern_elephc_web_server_port() -> Stmt {
    extern_fn("elephc_web_server_port", "elephc_web")
        .returns(CType::Int)
        .build()
}

/// `elephc_web_protocol` — transcribed from the PHP form.
fn decl_extern_elephc_web_protocol() -> Stmt {
    extern_fn("elephc_web_protocol", "elephc_web")
        .returns(CType::Str)
        .build()
}

/// `elephc_web_request_time` — transcribed from the PHP form.
fn decl_extern_elephc_web_request_time() -> Stmt {
    extern_fn("elephc_web_request_time", "elephc_web")
        .returns(CType::Int)
        .build()
}

/// `elephc_web_handle_uncaught_exception` — transcribed from the PHP form.
fn decl_extern_elephc_web_handle_uncaught_exception() -> Stmt {
    extern_fn("elephc_web_handle_uncaught_exception", "elephc_web")
        .returns(CType::Void)
        .build()
}

/// `elephc_web_env_count` — transcribed from the PHP form.
fn decl_extern_elephc_web_env_count() -> Stmt {
    extern_fn("elephc_web_env_count", "elephc_web")
        .returns(CType::Int)
        .build()
}

/// `elephc_web_env_name` — transcribed from the PHP form.
fn decl_extern_elephc_web_env_name() -> Stmt {
    extern_fn("elephc_web_env_name", "elephc_web")
        .param("i", CType::Int)
        .returns(CType::Str)
        .build()
}

/// `elephc_web_env_value` — transcribed from the PHP form.
fn decl_extern_elephc_web_env_value() -> Stmt {
    extern_fn("elephc_web_env_value", "elephc_web")
        .param("i", CType::Int)
        .returns(CType::Str)
        .build()
}

/// `elephc_web_multipart_query` — the plain multipart form fields as one url-encoded query.
fn decl_extern_elephc_web_multipart_query() -> Stmt {
    extern_fn("elephc_web_multipart_query", "elephc_web")
        .returns(CType::Str)
        .build()
}

/// `elephc_web_input_limits` — hands the ini's `max_input_vars` text to the bridge.
fn decl_extern_elephc_web_input_limits() -> Stmt {
    extern_fn("elephc_web_input_limits", "elephc_web")
        .param("raw_max_vars", CType::Str)
        .returns(CType::Void)
        .build()
}

/// `elephc_web_cookie_query` — the `Cookie` header as the url-encoded query for `$_COOKIE`.
fn decl_extern_elephc_web_cookie_query() -> Stmt {
    extern_fn("elephc_web_cookie_query", "elephc_web")
        .param("header", CType::Str)
        .returns(CType::Str)
        .build()
}

/// `elephc_web_input_exceeded` — logs php's warning for the limit the query engine reported.
fn decl_extern_elephc_web_input_exceeded() -> Stmt {
    extern_fn("elephc_web_input_exceeded", "elephc_web")
        .param("limit_plus_one", CType::Int)
        .returns(CType::Void)
        .build()
}

/// `elephc_web_input_nesting` — hands the ini's `max_input_nesting_level` text to the bridge.
fn decl_extern_elephc_web_input_nesting() -> Stmt {
    extern_fn("elephc_web_input_nesting", "elephc_web")
        .param("raw_nesting", CType::Str)
        .returns(CType::Void)
        .build()
}

/// `elephc_web_files_json` — the request's whole `$_FILES` array as JSON (empty when none).
fn decl_extern_elephc_web_files_json() -> Stmt {
    extern_fn("elephc_web_files_json", "elephc_web")
        .returns(CType::Str)
        .build()
}

/// `elephc_web_files_depth` — how many objects deep the `$_FILES` JSON nests.
fn decl_extern_elephc_web_files_depth() -> Stmt {
    extern_fn("elephc_web_files_depth", "elephc_web")
        .returns(CType::Int)
        .build()
}

/// `elephc_web_session_reset` — transcribed from the PHP form.
fn decl_extern_elephc_web_session_reset() -> Stmt {
    extern_fn("elephc_web_session_reset", "elephc_web")
        .returns(CType::Void)
        .build()
}

/// `elephc_web_session_get_name` — transcribed from the PHP form.
fn decl_extern_elephc_web_session_get_name() -> Stmt {
    extern_fn("elephc_web_session_get_name", "elephc_web")
        .returns(CType::Str)
        .build()
}

/// `elephc_web_remove_cookie`: drops a cookie's pending `Set-Cookie` headers.
fn decl_extern_elephc_web_remove_cookie() -> Stmt {
    extern_fn("elephc_web_remove_cookie", "elephc_web")
        .param("name", CType::Str)
        .returns(CType::Void)
        .build()
}

/// `elephc_web_session_set_name` — transcribed from the PHP form.
fn decl_extern_elephc_web_session_set_name() -> Stmt {
    extern_fn("elephc_web_session_set_name", "elephc_web")
        .param("name", CType::Str)
        .returns(CType::Void)
        .build()
}

/// `elephc_web_session_get_id` — transcribed from the PHP form.
fn decl_extern_elephc_web_session_get_id() -> Stmt {
    extern_fn("elephc_web_session_get_id", "elephc_web")
        .returns(CType::Str)
        .build()
}

/// `elephc_web_session_set_id` — transcribed from the PHP form.
fn decl_extern_elephc_web_session_set_id() -> Stmt {
    extern_fn("elephc_web_session_set_id", "elephc_web")
        .param("id", CType::Str)
        .returns(CType::Int)
        .build()
}

/// `elephc_web_session_clear_id` — clears the stored session ID before a new
/// `session_start()` generates one.
fn decl_extern_elephc_web_session_clear_id() -> Stmt {
    extern_fn("elephc_web_session_clear_id", "elephc_web")
        .returns(CType::Int)
        .build()
}

/// `elephc_web_session_get_status` — transcribed from the PHP form.
fn decl_extern_elephc_web_session_get_status() -> Stmt {
    extern_fn("elephc_web_session_get_status", "elephc_web")
        .returns(CType::Int)
        .build()
}

/// `elephc_web_session_set_status` — transcribed from the PHP form.
fn decl_extern_elephc_web_session_set_status() -> Stmt {
    extern_fn("elephc_web_session_set_status", "elephc_web")
        .param("status", CType::Int)
        .returns(CType::Void)
        .build()
}

/// `elephc_web_session_get_save_path` — transcribed from the PHP form.
fn decl_extern_elephc_web_session_get_save_path() -> Stmt {
    extern_fn("elephc_web_session_get_save_path", "elephc_web")
        .returns(CType::Str)
        .build()
}

/// `elephc_web_session_set_save_path` — transcribed from the PHP form.
fn decl_extern_elephc_web_session_set_save_path() -> Stmt {
    extern_fn("elephc_web_session_set_save_path", "elephc_web")
        .param("path", CType::Str)
        .returns(CType::Void)
        .build()
}

/// `elephc_web_session_get_cache_limiter` — transcribed from the PHP form.
fn decl_extern_elephc_web_session_get_cache_limiter() -> Stmt {
    extern_fn("elephc_web_session_get_cache_limiter", "elephc_web")
        .returns(CType::Str)
        .build()
}

/// `elephc_web_session_set_cache_limiter` — transcribed from the PHP form.
fn decl_extern_elephc_web_session_set_cache_limiter() -> Stmt {
    extern_fn("elephc_web_session_set_cache_limiter", "elephc_web")
        .param("v", CType::Str)
        .returns(CType::Void)
        .build()
}

/// `elephc_web_session_get_cache_expire` — transcribed from the PHP form.
fn decl_extern_elephc_web_session_get_cache_expire() -> Stmt {
    extern_fn("elephc_web_session_get_cache_expire", "elephc_web")
        .returns(CType::Int)
        .build()
}

/// `elephc_web_session_set_cache_expire` — transcribed from the PHP form.
fn decl_extern_elephc_web_session_set_cache_expire() -> Stmt {
    extern_fn("elephc_web_session_set_cache_expire", "elephc_web")
        .param("v", CType::Int)
        .returns(CType::Void)
        .build()
}

/// `elephc_web_session_get_cookie_lifetime` — transcribed from the PHP form.
fn decl_extern_elephc_web_session_get_cookie_lifetime() -> Stmt {
    extern_fn("elephc_web_session_get_cookie_lifetime", "elephc_web")
        .returns(CType::Int)
        .build()
}

/// `elephc_web_session_get_cookie_path` — transcribed from the PHP form.
fn decl_extern_elephc_web_session_get_cookie_path() -> Stmt {
    extern_fn("elephc_web_session_get_cookie_path", "elephc_web")
        .returns(CType::Str)
        .build()
}

/// `elephc_web_session_get_cookie_domain` — transcribed from the PHP form.
fn decl_extern_elephc_web_session_get_cookie_domain() -> Stmt {
    extern_fn("elephc_web_session_get_cookie_domain", "elephc_web")
        .returns(CType::Str)
        .build()
}

/// `elephc_web_session_get_cookie_secure` — transcribed from the PHP form.
fn decl_extern_elephc_web_session_get_cookie_secure() -> Stmt {
    extern_fn("elephc_web_session_get_cookie_secure", "elephc_web")
        .returns(CType::Int)
        .build()
}

/// `elephc_web_session_get_cookie_partitioned` — transcribed from the PHP form.
fn decl_extern_elephc_web_session_get_cookie_partitioned() -> Stmt {
    extern_fn("elephc_web_session_get_cookie_partitioned", "elephc_web")
        .returns(CType::Int)
        .build()
}

/// `elephc_web_session_get_cookie_httponly` — transcribed from the PHP form.
fn decl_extern_elephc_web_session_get_cookie_httponly() -> Stmt {
    extern_fn("elephc_web_session_get_cookie_httponly", "elephc_web")
        .returns(CType::Int)
        .build()
}

/// `elephc_web_session_get_cookie_samesite` — transcribed from the PHP form.
fn decl_extern_elephc_web_session_get_cookie_samesite() -> Stmt {
    extern_fn("elephc_web_session_get_cookie_samesite", "elephc_web")
        .returns(CType::Str)
        .build()
}

/// `elephc_web_session_set_cookie_params` — transcribed from the PHP form.
fn decl_extern_elephc_web_session_set_cookie_params() -> Stmt {
    extern_fn("elephc_web_session_set_cookie_params", "elephc_web")
        .param("lifetime", CType::Int)
        .param("path", CType::Str)
        .param("domain", CType::Str)
        .param("secure", CType::Int)
        .param("partitioned", CType::Int)
        .param("httponly", CType::Int)
        .param("samesite", CType::Str)
        .returns(CType::Void)
        .build()
}

/// `elephc_web_session_data_stage` — transcribed from the PHP form.
fn decl_extern_elephc_web_session_data_stage() -> Stmt {
    extern_fn("elephc_web_session_data_stage", "elephc_web")
        .param("len", CType::Int)
        .returns(CType::Ptr)
        .build()
}

/// `elephc_web_session_data_len` — transcribed from the PHP form.
fn decl_extern_elephc_web_session_data_len() -> Stmt {
    extern_fn("elephc_web_session_data_len", "elephc_web")
        .returns(CType::Int)
        .build()
}

/// `elephc_web_session_read_bytes` — transcribed from the PHP form.
fn decl_extern_elephc_web_session_read_bytes() -> Stmt {
    extern_fn("elephc_web_session_read_bytes", "elephc_web")
        .param("id", CType::Str)
        .param("save_path", CType::Str)
        .param("read_and_close", CType::Int)
        .returns(CType::Ptr)
        .build()
}

/// `elephc_web_session_last_read_ok` — transcribed from the PHP form.
fn decl_extern_elephc_web_session_last_read_ok() -> Stmt {
    extern_fn("elephc_web_session_last_read_ok", "elephc_web")
        .returns(CType::Int)
        .build()
}

/// `elephc_web_session_write_bytes` — transcribed from the PHP form.
fn decl_extern_elephc_web_session_write_bytes() -> Stmt {
    extern_fn("elephc_web_session_write_bytes", "elephc_web")
        .param("id", CType::Str)
        .param("save_path", CType::Str)
        .param("data", CType::Ptr)
        .param("data_len", CType::Int)
        .returns(CType::Int)
        .build()
}

/// `elephc_web_session_destroy` — transcribed from the PHP form.
fn decl_extern_elephc_web_session_destroy() -> Stmt {
    extern_fn("elephc_web_session_destroy", "elephc_web")
        .param("id", CType::Str)
        .param("save_path", CType::Str)
        .returns(CType::Int)
        .build()
}

/// `elephc_web_session_abort` — transcribed from the PHP form.
fn decl_extern_elephc_web_session_abort() -> Stmt {
    extern_fn("elephc_web_session_abort", "elephc_web")
        .param("id", CType::Str)
        .param("save_path", CType::Str)
        .returns(CType::Int)
        .build()
}

/// `elephc_web_session_create_id` — transcribed from the PHP form.
fn decl_extern_elephc_web_session_create_id() -> Stmt {
    extern_fn("elephc_web_session_create_id", "elephc_web")
        .param("prefix", CType::Str)
        .returns(CType::Str)
        .build()
}

/// `elephc_web_session_gc` — transcribed from the PHP form.
fn decl_extern_elephc_web_session_gc() -> Stmt {
    extern_fn("elephc_web_session_gc", "elephc_web")
        .param("save_path", CType::Str)
        .param("maxlifetime", CType::Int)
        .returns(CType::Int)
        .build()
}

/// `elephc_web_session_count_entries_bytes` — transcribed from the PHP form.
fn decl_extern_elephc_web_session_count_entries_bytes() -> Stmt {
    extern_fn("elephc_web_session_count_entries_bytes", "elephc_web")
        .param("data", CType::Ptr)
        .param("data_len", CType::Int)
        .returns(CType::Int)
        .build()
}

/// `elephc_web_session_entry_key_bytes` — transcribed from the PHP form.
fn decl_extern_elephc_web_session_entry_key_bytes() -> Stmt {
    extern_fn("elephc_web_session_entry_key_bytes", "elephc_web")
        .param("data", CType::Ptr)
        .param("data_len", CType::Int)
        .param("idx", CType::Int)
        .returns(CType::Ptr)
        .build()
}

/// `elephc_web_session_entry_value_bytes` — transcribed from the PHP form.
fn decl_extern_elephc_web_session_entry_value_bytes() -> Stmt {
    extern_fn("elephc_web_session_entry_value_bytes", "elephc_web")
        .param("data", CType::Ptr)
        .param("data_len", CType::Int)
        .param("idx", CType::Int)
        .returns(CType::Ptr)
        .build()
}

/// `elephc_web_session_snapshot_bytes` — transcribed from the PHP form.
fn decl_extern_elephc_web_session_snapshot_bytes() -> Stmt {
    extern_fn("elephc_web_session_snapshot_bytes", "elephc_web")
        .returns(CType::Ptr)
        .build()
}

/// `elephc_web_session_file_exists` — transcribed from the PHP form.
fn decl_extern_elephc_web_session_file_exists() -> Stmt {
    extern_fn("elephc_web_session_file_exists", "elephc_web")
        .param("id", CType::Str)
        .param("save_path", CType::Str)
        .returns(CType::Int)
        .build()
}

/// `elephc_web_session_touch` — transcribed from the PHP form.
fn decl_extern_elephc_web_session_touch() -> Stmt {
    extern_fn("elephc_web_session_touch", "elephc_web")
        .param("id", CType::Str)
        .param("save_path", CType::Str)
        .returns(CType::Int)
        .build()
}

/// `elephc_web_session_should_gc` — transcribed from the PHP form.
fn decl_extern_elephc_web_session_should_gc() -> Stmt {
    extern_fn("elephc_web_session_should_gc", "elephc_web")
        .returns(CType::Int)
        .build()
}

/// `elephc_web_session_get_strict_mode` — transcribed from the PHP form.
fn decl_extern_elephc_web_session_get_strict_mode() -> Stmt {
    extern_fn("elephc_web_session_get_strict_mode", "elephc_web")
        .returns(CType::Int)
        .build()
}

/// `elephc_web_session_set_strict_mode` — transcribed from the PHP form.
fn decl_extern_elephc_web_session_set_strict_mode() -> Stmt {
    extern_fn("elephc_web_session_set_strict_mode", "elephc_web")
        .param("v", CType::Int)
        .returns(CType::Void)
        .build()
}

/// `elephc_web_session_get_serialize_handler` — transcribed from the PHP form.
fn decl_extern_elephc_web_session_get_serialize_handler() -> Stmt {
    extern_fn("elephc_web_session_get_serialize_handler", "elephc_web")
        .returns(CType::Str)
        .build()
}

/// `elephc_web_session_set_serialize_handler` — transcribed from the PHP form.
fn decl_extern_elephc_web_session_set_serialize_handler() -> Stmt {
    extern_fn("elephc_web_session_set_serialize_handler", "elephc_web")
        .param("v", CType::Str)
        .returns(CType::Void)
        .build()
}

/// `elephc_web_session_get_gc_probability` — transcribed from the PHP form.
fn decl_extern_elephc_web_session_get_gc_probability() -> Stmt {
    extern_fn("elephc_web_session_get_gc_probability", "elephc_web")
        .returns(CType::Int)
        .build()
}

/// `elephc_web_session_set_gc_probability` — transcribed from the PHP form.
fn decl_extern_elephc_web_session_set_gc_probability() -> Stmt {
    extern_fn("elephc_web_session_set_gc_probability", "elephc_web")
        .param("v", CType::Int)
        .returns(CType::Void)
        .build()
}

/// `elephc_web_session_get_gc_divisor` — transcribed from the PHP form.
fn decl_extern_elephc_web_session_get_gc_divisor() -> Stmt {
    extern_fn("elephc_web_session_get_gc_divisor", "elephc_web")
        .returns(CType::Int)
        .build()
}

/// `elephc_web_session_set_gc_divisor` — transcribed from the PHP form.
fn decl_extern_elephc_web_session_set_gc_divisor() -> Stmt {
    extern_fn("elephc_web_session_set_gc_divisor", "elephc_web")
        .param("v", CType::Int)
        .returns(CType::Void)
        .build()
}

/// `elephc_web_session_get_gc_maxlifetime` — transcribed from the PHP form.
fn decl_extern_elephc_web_session_get_gc_maxlifetime() -> Stmt {
    extern_fn("elephc_web_session_get_gc_maxlifetime", "elephc_web")
        .returns(CType::Int)
        .build()
}

/// `elephc_web_session_set_gc_maxlifetime` — transcribed from the PHP form.
fn decl_extern_elephc_web_session_set_gc_maxlifetime() -> Stmt {
    extern_fn("elephc_web_session_set_gc_maxlifetime", "elephc_web")
        .param("v", CType::Int)
        .returns(CType::Void)
        .build()
}

/// `elephc_web_session_get_sid_length` — transcribed from the PHP form.
fn decl_extern_elephc_web_session_get_sid_length() -> Stmt {
    extern_fn("elephc_web_session_get_sid_length", "elephc_web")
        .returns(CType::Int)
        .build()
}

/// `elephc_web_session_set_sid_length` — transcribed from the PHP form.
fn decl_extern_elephc_web_session_set_sid_length() -> Stmt {
    extern_fn("elephc_web_session_set_sid_length", "elephc_web")
        .param("v", CType::Int)
        .returns(CType::Int)
        .build()
}

/// `elephc_web_session_get_sid_bits_per_character` — transcribed from the PHP form.
fn decl_extern_elephc_web_session_get_sid_bits_per_character() -> Stmt {
    extern_fn("elephc_web_session_get_sid_bits_per_character", "elephc_web")
        .returns(CType::Int)
        .build()
}

/// `elephc_web_session_set_sid_bits_per_character` — transcribed from the PHP form.
fn decl_extern_elephc_web_session_set_sid_bits_per_character() -> Stmt {
    extern_fn("elephc_web_session_set_sid_bits_per_character", "elephc_web")
        .param("v", CType::Int)
        .returns(CType::Int)
        .build()
}

/// `elephc_web_session_count_entries_bin_bytes` — transcribed from the PHP form.
fn decl_extern_elephc_web_session_count_entries_bin_bytes() -> Stmt {
    extern_fn("elephc_web_session_count_entries_bin_bytes", "elephc_web")
        .param("data", CType::Ptr)
        .param("data_len", CType::Int)
        .returns(CType::Int)
        .build()
}

/// `elephc_web_session_entry_key_bin_bytes` — transcribed from the PHP form.
fn decl_extern_elephc_web_session_entry_key_bin_bytes() -> Stmt {
    extern_fn("elephc_web_session_entry_key_bin_bytes", "elephc_web")
        .param("data", CType::Ptr)
        .param("data_len", CType::Int)
        .param("idx", CType::Int)
        .returns(CType::Ptr)
        .build()
}

/// `elephc_web_session_entry_value_bin_bytes` — transcribed from the PHP form.
fn decl_extern_elephc_web_session_entry_value_bin_bytes() -> Stmt {
    extern_fn("elephc_web_session_entry_value_bin_bytes", "elephc_web")
        .param("data", CType::Ptr)
        .param("data_len", CType::Int)
        .param("idx", CType::Int)
        .returns(CType::Ptr)
        .build()
}

/// `elephc_web_session_get_referer_check` — transcribed from the PHP form.
fn decl_extern_elephc_web_session_get_referer_check() -> Stmt {
    extern_fn("elephc_web_session_get_referer_check", "elephc_web")
        .returns(CType::Str)
        .build()
}

/// `elephc_web_session_set_referer_check` — transcribed from the PHP form.
fn decl_extern_elephc_web_session_set_referer_check() -> Stmt {
    extern_fn("elephc_web_session_set_referer_check", "elephc_web")
        .param("v", CType::Str)
        .returns(CType::Void)
        .build()
}

/// `elephc_web_session_get_use_only_cookies` — transcribed from the PHP form.
fn decl_extern_elephc_web_session_get_use_only_cookies() -> Stmt {
    extern_fn("elephc_web_session_get_use_only_cookies", "elephc_web")
        .returns(CType::Int)
        .build()
}

/// `elephc_web_session_set_use_only_cookies` — transcribed from the PHP form.
fn decl_extern_elephc_web_session_set_use_only_cookies() -> Stmt {
    extern_fn("elephc_web_session_set_use_only_cookies", "elephc_web")
        .param("v", CType::Int)
        .returns(CType::Void)
        .build()
}

/// `elephc_web_session_get_use_cookies` — transcribed from the PHP form.
fn decl_extern_elephc_web_session_get_use_cookies() -> Stmt {
    extern_fn("elephc_web_session_get_use_cookies", "elephc_web")
        .returns(CType::Int)
        .build()
}

/// `elephc_web_session_set_use_cookies` — transcribed from the PHP form.
fn decl_extern_elephc_web_session_set_use_cookies() -> Stmt {
    extern_fn("elephc_web_session_set_use_cookies", "elephc_web")
        .param("v", CType::Int)
        .returns(CType::Void)
        .build()
}

/// `elephc_web_session_get_lazy_write` — transcribed from the PHP form.
fn decl_extern_elephc_web_session_get_lazy_write() -> Stmt {
    extern_fn("elephc_web_session_get_lazy_write", "elephc_web")
        .returns(CType::Int)
        .build()
}

/// `elephc_web_session_set_lazy_write` — transcribed from the PHP form.
fn decl_extern_elephc_web_session_set_lazy_write() -> Stmt {
    extern_fn("elephc_web_session_set_lazy_write", "elephc_web")
        .param("v", CType::Int)
        .returns(CType::Void)
        .build()
}

/// `elephc_web_session_get_use_trans_sid` — transcribed from the PHP form.
fn decl_extern_elephc_web_session_get_use_trans_sid() -> Stmt {
    extern_fn("elephc_web_session_get_use_trans_sid", "elephc_web")
        .returns(CType::Int)
        .build()
}

/// `elephc_web_session_set_use_trans_sid` — transcribed from the PHP form.
fn decl_extern_elephc_web_session_set_use_trans_sid() -> Stmt {
    extern_fn("elephc_web_session_set_use_trans_sid", "elephc_web")
        .param("v", CType::Int)
        .returns(CType::Void)
        .build()
}

/// `elephc_web_session_get_trans_sid_tags` — transcribed from the PHP form.
fn decl_extern_elephc_web_session_get_trans_sid_tags() -> Stmt {
    extern_fn("elephc_web_session_get_trans_sid_tags", "elephc_web")
        .returns(CType::Str)
        .build()
}

/// `elephc_web_session_set_trans_sid_tags` — transcribed from the PHP form.
fn decl_extern_elephc_web_session_set_trans_sid_tags() -> Stmt {
    extern_fn("elephc_web_session_set_trans_sid_tags", "elephc_web")
        .param("v", CType::Str)
        .returns(CType::Void)
        .build()
}

/// `elephc_web_session_get_trans_sid_hosts` — transcribed from the PHP form.
fn decl_extern_elephc_web_session_get_trans_sid_hosts() -> Stmt {
    extern_fn("elephc_web_session_get_trans_sid_hosts", "elephc_web")
        .returns(CType::Str)
        .build()
}

/// `elephc_web_session_set_trans_sid_hosts` — transcribed from the PHP form.
fn decl_extern_elephc_web_session_set_trans_sid_hosts() -> Stmt {
    extern_fn("elephc_web_session_set_trans_sid_hosts", "elephc_web")
        .param("v", CType::Str)
        .returns(CType::Void)
        .build()
}

/// `elephc_web_session_get_upload_progress_enabled` — transcribed from the PHP form.
fn decl_extern_elephc_web_session_get_upload_progress_enabled() -> Stmt {
    extern_fn("elephc_web_session_get_upload_progress_enabled", "elephc_web")
        .returns(CType::Int)
        .build()
}

/// `elephc_web_session_set_upload_progress_enabled` — transcribed from the PHP form.
fn decl_extern_elephc_web_session_set_upload_progress_enabled() -> Stmt {
    extern_fn("elephc_web_session_set_upload_progress_enabled", "elephc_web")
        .param("v", CType::Int)
        .returns(CType::Void)
        .build()
}

/// `elephc_web_session_get_upload_progress_cleanup` — transcribed from the PHP form.
fn decl_extern_elephc_web_session_get_upload_progress_cleanup() -> Stmt {
    extern_fn("elephc_web_session_get_upload_progress_cleanup", "elephc_web")
        .returns(CType::Int)
        .build()
}

/// `elephc_web_session_set_upload_progress_cleanup` — transcribed from the PHP form.
fn decl_extern_elephc_web_session_set_upload_progress_cleanup() -> Stmt {
    extern_fn("elephc_web_session_set_upload_progress_cleanup", "elephc_web")
        .param("v", CType::Int)
        .returns(CType::Void)
        .build()
}

/// `elephc_web_session_get_upload_progress_prefix` — transcribed from the PHP form.
fn decl_extern_elephc_web_session_get_upload_progress_prefix() -> Stmt {
    extern_fn("elephc_web_session_get_upload_progress_prefix", "elephc_web")
        .returns(CType::Str)
        .build()
}

/// `elephc_web_session_set_upload_progress_prefix` — transcribed from the PHP form.
fn decl_extern_elephc_web_session_set_upload_progress_prefix() -> Stmt {
    extern_fn("elephc_web_session_set_upload_progress_prefix", "elephc_web")
        .param("v", CType::Str)
        .returns(CType::Void)
        .build()
}

/// `elephc_web_session_get_upload_progress_name` — transcribed from the PHP form.
fn decl_extern_elephc_web_session_get_upload_progress_name() -> Stmt {
    extern_fn("elephc_web_session_get_upload_progress_name", "elephc_web")
        .returns(CType::Str)
        .build()
}

/// `elephc_web_session_set_upload_progress_name` — transcribed from the PHP form.
fn decl_extern_elephc_web_session_set_upload_progress_name() -> Stmt {
    extern_fn("elephc_web_session_set_upload_progress_name", "elephc_web")
        .param("v", CType::Str)
        .returns(CType::Void)
        .build()
}

/// `elephc_web_session_get_upload_progress_freq` — transcribed from the PHP form.
fn decl_extern_elephc_web_session_get_upload_progress_freq() -> Stmt {
    extern_fn("elephc_web_session_get_upload_progress_freq", "elephc_web")
        .returns(CType::Str)
        .build()
}

/// `elephc_web_session_set_upload_progress_freq` — transcribed from the PHP form.
fn decl_extern_elephc_web_session_set_upload_progress_freq() -> Stmt {
    extern_fn("elephc_web_session_set_upload_progress_freq", "elephc_web")
        .param("v", CType::Str)
        .returns(CType::Void)
        .build()
}

/// `elephc_web_session_get_upload_progress_min_freq` — transcribed from the PHP form.
fn decl_extern_elephc_web_session_get_upload_progress_min_freq() -> Stmt {
    extern_fn("elephc_web_session_get_upload_progress_min_freq", "elephc_web")
        .returns(CType::Str)
        .build()
}

/// `elephc_web_session_set_upload_progress_min_freq` — transcribed from the PHP form.
fn decl_extern_elephc_web_session_set_upload_progress_min_freq() -> Stmt {
    extern_fn("elephc_web_session_set_upload_progress_min_freq", "elephc_web")
        .param("v", CType::Str)
        .returns(CType::Void)
        .build()
}

/// `elephc_web_session_get_auto_start` — transcribed from the PHP form.
fn decl_extern_elephc_web_session_get_auto_start() -> Stmt {
    extern_fn("elephc_web_session_get_auto_start", "elephc_web")
        .returns(CType::Int)
        .build()
}

/// `elephc_web_session_set_auto_start` — transcribed from the PHP form.
fn decl_extern_elephc_web_session_set_auto_start() -> Stmt {
    extern_fn("elephc_web_session_set_auto_start", "elephc_web")
        .param("v", CType::Int)
        .returns(CType::Void)
        .build()
}

/// `__elephc_php_version_id` — transcribed from the PHP form.
fn decl_fn_elephc_php_version_id(version_id: u32) -> Stmt {
    function("__elephc_php_version_id")
        .returns(TypeExpr::Int)
        .body(vec![
            s_return(e_int(i64::from(version_id))),
        ])
        .build()
}

/// `bootstrap 1` — transcribed from the PHP form.
fn decl_stmt_bootstrap_1() -> Stmt {
    s_expr(e_call("elephc_web_session_reset", vec![]))
}

/// `bootstrap 2` — transcribed from the PHP form.
fn decl_stmt_bootstrap_2() -> Stmt {
    s_assign("_SERVER", e_array(vec![]))
}

/// `bootstrap 3` — transcribed from the PHP form.
fn decl_stmt_bootstrap_3() -> Stmt {
    s_assign("_SESSION", e_array(vec![]))
}

/// `bootstrap 4` — transcribed from the PHP form.
fn decl_stmt_bootstrap_4() -> Stmt {
    s_array_assign("_SERVER", e_str("REQUEST_METHOD"), e_call("elephc_web_method", vec![]))
}

/// `bootstrap 5` — transcribed from the PHP form.
fn decl_stmt_bootstrap_5() -> Stmt {
    s_array_assign("_SERVER", e_str("REQUEST_URI"), e_call("elephc_web_uri", vec![]))
}

/// `bootstrap 6` — transcribed from the PHP form.
fn decl_stmt_bootstrap_6() -> Stmt {
    s_array_assign("_SERVER", e_str("QUERY_STRING"), e_call("elephc_web_query_string", vec![]))
}

/// `bootstrap 6a` — `$_SERVER['SCRIPT_FILENAME'] = __FILE__;`, transcribed from the PHP form.
///
/// LETTERED RATHER THAN RENUMBERED. The bootstrap statements run where they sit, so position is
/// semantics: these four belong between `QUERY_STRING` (`bootstrap 6`) and the header sweep
/// (`bootstrap 7`), which is where the PHP form put them. Renumbering the thirty-eight helpers
/// that follow would touch every one of them to say the same thing this suffix says.
fn decl_stmt_bootstrap_6a() -> Stmt {
    s_array_assign("_SERVER", e_str("SCRIPT_FILENAME"), e_magic_file())
}

/// `bootstrap 6b` — `$_SERVER['DOCUMENT_ROOT'] = __DIR__;`, transcribed from the PHP form.
fn decl_stmt_bootstrap_6b() -> Stmt {
    s_array_assign("_SERVER", e_str("DOCUMENT_ROOT"), e_magic_dir())
}

/// `bootstrap 6c` — `$_SERVER['SCRIPT_NAME'] = '/' . basename(__FILE__);`, transcribed from the
/// PHP form.
fn decl_stmt_bootstrap_6c() -> Stmt {
    s_array_assign("_SERVER", e_str("SCRIPT_NAME"), e_binop(e_str("/"), BinOp::Concat, e_call("basename", vec![e_magic_file()])))
}

/// `bootstrap 6d` — `$_SERVER['PHP_SELF'] = $_SERVER['SCRIPT_NAME'];`, transcribed from the PHP
/// form. It READS the slot `bootstrap 6c` wrote, so it must stay after it.
fn decl_stmt_bootstrap_6d() -> Stmt {
    s_array_assign("_SERVER", e_str("PHP_SELF"), e_index(e_var("_SERVER"), e_str("SCRIPT_NAME")))
}

/// `bootstrap 7` — transcribed from the PHP form.
fn decl_stmt_bootstrap_7() -> Stmt {
    s_assign("__elephc_hc", e_call("elephc_web_header_count", vec![]))
}

/// `bootstrap 8` — transcribed from the PHP form.
fn decl_stmt_bootstrap_8() -> Stmt {
    s_for(Some(s_assign("__elephc_i", e_int(0))), Some(e_binop(e_var("__elephc_i"), BinOp::Lt, e_var("__elephc_hc"))), Some(s_expr(e_post_inc("__elephc_i"))), vec![
        s_assign("__elephc_hn", e_call("elephc_web_header_name", vec![e_var("__elephc_i")])),
        s_assign("__elephc_hv", e_call("elephc_web_header_value", vec![e_var("__elephc_i")])),
        s_array_assign("_SERVER", e_binop(e_str("HTTP_"), BinOp::Concat, e_call("strtoupper", vec![e_call("str_replace", vec![e_str("-"), e_str("_"), e_var("__elephc_hn")])])), e_var("__elephc_hv")),
        s_assign("__elephc_up", e_call("strtoupper", vec![e_var("__elephc_hn")])),
        s_if(
            e_binop(e_var("__elephc_up"), BinOp::StrictEq, e_str("CONTENT-TYPE")),
            vec![
                s_array_assign("_SERVER", e_str("CONTENT_TYPE"), e_var("__elephc_hv")),
            ],
            vec![],
            None,
        ),
        s_if(
            e_binop(e_var("__elephc_up"), BinOp::StrictEq, e_str("CONTENT-LENGTH")),
            vec![
                s_array_assign("_SERVER", e_str("CONTENT_LENGTH"), e_var("__elephc_hv")),
            ],
            vec![],
            None,
        ),
    ])
}

/// `bootstrap 9` — transcribed from the PHP form.
fn decl_stmt_bootstrap_9() -> Stmt {
    s_array_assign("_SERVER", e_str("REMOTE_ADDR"), e_call("elephc_web_remote_addr", vec![]))
}

/// `bootstrap 10` — transcribed from the PHP form.
fn decl_stmt_bootstrap_10() -> Stmt {
    s_array_assign("_SERVER", e_str("REMOTE_PORT"), e_call("elephc_web_remote_port", vec![]))
}

/// `bootstrap 11` — transcribed from the PHP form.
fn decl_stmt_bootstrap_11() -> Stmt {
    s_array_assign("_SERVER", e_str("SERVER_ADDR"), e_call("elephc_web_server_addr", vec![]))
}

/// `bootstrap 12` — transcribed from the PHP form.
fn decl_stmt_bootstrap_12() -> Stmt {
    s_array_assign("_SERVER", e_str("SERVER_PORT"), e_call("elephc_web_server_port", vec![]))
}

/// `bootstrap 13` — transcribed from the PHP form.
fn decl_stmt_bootstrap_13() -> Stmt {
    s_array_assign("_SERVER", e_str("SERVER_NAME"), e_call("elephc_web_server_addr", vec![]))
}

/// `bootstrap 14` — transcribed from the PHP form.
fn decl_stmt_bootstrap_14() -> Stmt {
    s_array_assign("_SERVER", e_str("SERVER_PROTOCOL"), e_call("elephc_web_protocol", vec![]))
}

/// `bootstrap 15` — transcribed from the PHP form.
fn decl_stmt_bootstrap_15() -> Stmt {
    s_array_assign("_SERVER", e_str("REQUEST_TIME"), e_call("elephc_web_request_time", vec![]))
}

/// `bootstrap 15a` — `$_SERVER['REQUEST_TIME_FLOAT'] = microtime(true);`, the float twin of
/// `REQUEST_TIME` that php's SAPIs set (`php -S` lists it), transcribed from the PHP form.
fn decl_stmt_bootstrap_15a() -> Stmt {
    s_array_assign("_SERVER", e_str("REQUEST_TIME_FLOAT"), e_call("microtime", vec![e_bool(true)]))
}

/// `bootstrap 16` — transcribed from the PHP form.
fn decl_stmt_bootstrap_16() -> Stmt {
    s_array_assign(
        "_SERVER",
        e_str("REQUEST_SCHEME"),
        e_call("elephc_web_request_scheme", vec![]),
    )
}

/// `bootstrap 45` — sets the PHP `HTTPS` convention only for a trusted https request.
fn decl_stmt_bootstrap_45() -> Stmt {
    s_if(
        e_call("elephc_web_is_https", vec![]),
        vec![s_array_assign("_SERVER", e_str("HTTPS"), e_str("on"))],
        vec![],
        None,
    )
}

/// `bootstrap 17` — transcribed from the PHP form.
fn decl_stmt_bootstrap_17() -> Stmt {
    s_array_assign("_SERVER", e_str("GATEWAY_INTERFACE"), e_str("CGI/1.1"))
}

/// `bootstrap 18` — transcribed from the PHP form.
fn decl_stmt_bootstrap_18() -> Stmt {
    s_array_assign("_SERVER", e_str("SERVER_SOFTWARE"), e_str("elephc"))
}

/// `bootstrap 19` — transcribed from the PHP form.
fn decl_stmt_bootstrap_19() -> Stmt {
    s_assign("_GET", e_array(vec![]))
}

/// `bootstrap 20` — transcribed from the PHP form.
fn decl_stmt_bootstrap_20() -> Stmt {
    s_assign("__elephc_qs", e_call("elephc_web_query_string", vec![]))
}

/// `bootstrap 21` — `$_GET` is the query string parsed the way php parses it: `parse_str()`'s
/// rules, which php's own request-variable parser shares (`c[]=x&c[]=y` nests into `['c' => [...]]`,
/// `+` is a space, a key's dots and spaces become underscores). The hand-rolled split this
/// replaced kept `c[]` as a literal key and left `+` alone, so every array-shaped query
/// parameter reached the application as a different request than `php -S` served.
fn decl_stmt_bootstrap_21() -> Stmt {
    s_if(
        e_binop(e_var("__elephc_qs"), BinOp::StrictNotEq, e_str("")),
        // The `parse_str` engine owns php's rules for names (`a[b]`, `c[]`, mangling), the
        // nesting limit and `max_input_vars`; it stops reading after the limit, so an
        // oversized query costs a bounded amount.
        vec![
            s_assign("__elephc_gp", e_array(vec![])),
            s_expr(e_call("elephc_web_input_exceeded", vec![e_call("__elephc_parse_str", vec![e_var("__elephc_qs"), e_var("__elephc_gp")])])),
            s_assign("_GET", e_var("__elephc_gp")),
        ],
        vec![],
        None,
    )
}

/// `bootstrap input limits` — hands php's `max_input_vars` ini value to the bridge, which
/// bounds the multipart part count and the `$_COOKIE` scan with it, before any input is read.
fn decl_stmt_input_limits() -> Stmt {
    s_expr(e_call("elephc_web_input_limits", vec![e_cast(CastType::String, e_call("ini_get", vec![e_str("max_input_vars")]))]))
}

/// `bootstrap input nesting` — hands php's `max_input_nesting_level` to the bridge, which
/// applies it when it registers the `$_FILES` names.
fn decl_stmt_input_nesting() -> Stmt {
    s_expr(e_call("elephc_web_input_nesting", vec![e_cast(CastType::String, e_call("ini_get", vec![e_str("max_input_nesting_level")]))]))
}

/// `bootstrap 22` — transcribed from the PHP form.
fn decl_stmt_bootstrap_22() -> Stmt {
    s_assign("_POST", e_array(vec![]))
}

/// `bootstrap 23` — transcribed from the PHP form.
fn decl_stmt_bootstrap_23() -> Stmt {
    s_assign("__elephc_ct", e_ternary(e_call("isset", vec![e_index(e_var("_SERVER"), e_str("CONTENT_TYPE"))]), e_index(e_var("_SERVER"), e_str("CONTENT_TYPE")), e_str("")))
}

/// `bootstrap 24` — an urlencoded request body fills `$_POST` with the same rules as `$_GET`
/// (see `bootstrap 21`).
fn decl_stmt_bootstrap_24() -> Stmt {
    s_if(
        e_binop(
            e_binop(e_index(e_var("_SERVER"), e_str("REQUEST_METHOD")), BinOp::StrictEq, e_str("POST")),
            BinOp::And,
            e_binop(e_call("strpos", vec![e_call("strtoupper", vec![e_var("__elephc_ct")]), e_str("APPLICATION/X-WWW-FORM-URLENCODED")]), BinOp::StrictNotEq, e_bool(false)),
        ),
        vec![
            s_assign("__elephc_body_len", e_call("elephc_web_body_len", vec![])),
            s_assign("__elephc_body", e_str("")),
            s_if(
                e_binop(e_var("__elephc_body_len"), BinOp::Gt, e_int(0)),
                vec![
                    s_assign("__elephc_body", e_call("__elephc_ptr_read_string", vec![e_call("elephc_web_body_ptr", vec![]), e_var("__elephc_body_len")])),
                ],
                vec![],
                None,
            ),
            s_if(
                e_binop(e_var("__elephc_body"), BinOp::StrictNotEq, e_str("")),
                // Same engine as `$_GET`. A raw NUL byte is escaped first: php keeps it in a
                // value and cuts a name at it, while the engine reads its input as a C string.
                vec![
                    s_if(
                        e_binop(e_call("strpos", vec![e_var("__elephc_body"), e_str("\0")]), BinOp::StrictNotEq, e_bool(false)),
                        vec![
                            s_assign("__elephc_body", e_call("str_replace", vec![e_str("\0"), e_str("%00"), e_var("__elephc_body")])),
                        ],
                        vec![],
                        None,
                    ),
                    s_assign("__elephc_pp", e_array(vec![])),
                    s_expr(e_call("elephc_web_input_exceeded", vec![e_call("__elephc_parse_str", vec![e_var("__elephc_body"), e_var("__elephc_pp")])])),
                    s_assign("_POST", e_var("__elephc_pp")),
                ],
                vec![],
                None,
            ),
        ],
        vec![],
        None,
    )
}

/// `bootstrap 25` — transcribed from the PHP form.
fn decl_stmt_bootstrap_25() -> Stmt {
    s_assign("_FILES", e_array(vec![]))
}

/// `bootstrap 26` — transcribed from the PHP form.
fn decl_stmt_bootstrap_26() -> Stmt {
    s_if(
        e_binop(
            e_binop(e_index(e_var("_SERVER"), e_str("REQUEST_METHOD")), BinOp::StrictEq, e_str("POST")),
            BinOp::And,
            e_binop(e_call("strpos", vec![e_call("strtoupper", vec![e_var("__elephc_ct")]), e_str("MULTIPART/FORM-DATA")]), BinOp::StrictNotEq, e_bool(false)),
        ),
        vec![
            // The bridge has already split the body: the plain form fields arrive as one
            // url-encoded query, read by the same engine as `$_GET` and the urlencoded body,
            // so `a[b]`, `c[]`, name mangling and the limits behave the same.
            s_assign("__elephc_mpq", e_call("elephc_web_multipart_query", vec![])),
            s_if(
                e_binop(e_var("__elephc_mpq"), BinOp::StrictNotEq, e_str("")),
                vec![
                    s_assign("__elephc_pp", e_array(vec![])),
                    s_expr(e_call("elephc_web_input_exceeded", vec![e_call("__elephc_parse_str", vec![e_var("__elephc_mpq"), e_var("__elephc_pp")])])),
                    s_assign("_POST", e_var("__elephc_pp")),
                ],
                vec![],
                None,
            ),
            // The bridge builds `$_FILES` itself (php's registration rules, nesting limit
            // included) and hands it over as JSON: php does not count the attributes it
            // generates for an upload against `max_input_vars`, and the `parse_str` engine
            // would. `json_decode(…, true)` restores php's integer keys and integer leaves.
            s_assign("__elephc_mpj", e_call("elephc_web_files_json", vec![])),
            s_if(
                e_binop(e_var("__elephc_mpj"), BinOp::StrictNotEq, e_str("")),
                vec![
                    // The depth is the document's own: a name accepted under a raised
                    // `max_input_nesting_level` nests deeper than json_decode's default 512.
                    s_assign("__elephc_mpf", e_call("json_decode", vec![e_var("__elephc_mpj"), e_bool(true), e_call("elephc_web_files_depth", vec![])])),
                    s_foreach(e_var("__elephc_mpf"), Some("__elephc_mpk"), "__elephc_mpe", vec![
                        s_array_assign("_FILES", e_var("__elephc_mpk"), e_var("__elephc_mpe")),
                    ]),
                ],
                vec![],
                None,
            ),
        ],
        vec![],
        None,
    )
}

/// `bootstrap 27` — transcribed from the PHP form.
fn decl_stmt_bootstrap_27() -> Stmt {
    s_assign("_COOKIE", e_array(vec![]))
}

/// `bootstrap 28` — transcribed from the PHP form.
fn decl_stmt_bootstrap_28() -> Stmt {
    s_assign("__elephc_ck", e_ternary(e_call("isset", vec![e_index(e_var("_SERVER"), e_str("HTTP_COOKIE"))]), e_index(e_var("_SERVER"), e_str("HTTP_COOKIE")), e_str("")))
}

/// `bootstrap 29` — transcribed from the PHP form.
fn decl_stmt_bootstrap_29() -> Stmt {
    s_if(
        e_binop(e_var("__elephc_ck"), BinOp::StrictNotEq, e_str("")),
        // The bridge reads the header with php's cookie syntax (first plain cookie wins,
        // `rawurldecode`d values, at most `max_input_vars` of them) and hands back a query
        // the `parse_str` engine turns into `$_COOKIE`.
        vec![
            s_assign("__elephc_cp", e_array(vec![])),
            s_expr(e_call("__elephc_parse_str", vec![e_call("elephc_web_cookie_query", vec![e_var("__elephc_ck")]), e_var("__elephc_cp")])),
            s_assign("_COOKIE", e_var("__elephc_cp")),
        ],
        vec![],
        None,
    )
}

/// `bootstrap 30` — transcribed from the PHP form.
fn decl_stmt_bootstrap_30(populate_request: bool) -> Stmt {
    if !populate_request {
        return s_expr(e_int(0));
    }
    s_assign("_REQUEST", e_array(vec![]))
}

/// `bootstrap 31` — transcribed from the PHP form.
fn decl_stmt_bootstrap_31(populate_request: bool) -> Stmt {
    if !populate_request {
        return s_expr(e_int(0));
    }
    // php merges the sources of `$_REQUEST` recursively: a nested array from `$_POST` is laid
    // over the same array from `$_GET` key by key, not swapped in whole.
    s_assign("_REQUEST", e_call("__elephc_request_merge", vec![e_var("_REQUEST"), e_var("_GET")]))
}

/// `__elephc_request_merge` — lays `$over` on `$base` the way php builds `$_REQUEST`: a key
/// present in both as arrays merges recursively, any other key takes the `$over` value.
fn decl_fn_elephc_request_merge() -> Stmt {
    function("__elephc_request_merge")
        .param("base", t_mixed())
        .param("over", t_mixed())
        .returns(t_mixed())
        .body(vec![
            s_foreach(e_var("over"), Some("k"), "v", vec![
                s_if(
                    e_binop(
                        e_call("is_array", vec![e_var("v")]),
                        BinOp::And,
                        e_binop(
                            e_call("isset", vec![e_index(e_var("base"), e_var("k"))]),
                            BinOp::And,
                            e_call("is_array", vec![e_index(e_var("base"), e_var("k"))]),
                        ),
                    ),
                    vec![
                        s_array_assign("base", e_var("k"), e_call("__elephc_request_merge", vec![e_index(e_var("base"), e_var("k")), e_var("v")])),
                    ],
                    vec![],
                    Some(vec![
                        s_array_assign("base", e_var("k"), e_var("v")),
                    ]),
                ),
            ]),
            s_return(e_var("base")),
        ])
        .build()
}

/// `bootstrap 32` — transcribed from the PHP form.
fn decl_stmt_bootstrap_32(populate_request: bool) -> Stmt {
    if !populate_request {
        return s_expr(e_int(0));
    }
    s_assign("_REQUEST", e_call("__elephc_request_merge", vec![e_var("_REQUEST"), e_var("_POST")]))
}

/// `bootstrap 33` — transcribed from the PHP form.
fn decl_stmt_bootstrap_33() -> Stmt {
    s_assign("_ENV", e_array(vec![]))
}

/// `bootstrap 34` — transcribed from the PHP form.
fn decl_stmt_bootstrap_34() -> Stmt {
    s_assign("__elephc_envc", e_call("elephc_web_env_count", vec![]))
}

/// `bootstrap 35` — transcribed from the PHP form.
fn decl_stmt_bootstrap_35() -> Stmt {
    s_for(Some(s_assign("__elephc_envi", e_int(0))), Some(e_binop(e_var("__elephc_envi"), BinOp::Lt, e_var("__elephc_envc"))), Some(s_expr(e_post_inc("__elephc_envi"))), vec![
        s_array_assign("_ENV", e_call("elephc_web_env_name", vec![e_var("__elephc_envi")]), e_call("elephc_web_env_value", vec![e_var("__elephc_envi")])),
    ])
}

/// php's refusal to touch the response head once output was sent (`php -n -S`, output_buffering
/// off): `Warning: <head>FILE:LINE<tail>`, then `$on_refuse` runs when the headers are already
/// sent.
fn headers_sent_refusal(message_head: &str, message_tail: &str, on_refuse: Stmt) -> Vec<Stmt> {
    vec![
        s_assign("__elephc_sent_file", e_str("")),
        s_assign("__elephc_sent_line", e_int(0)),
        s_if(
            e_call("headers_sent", vec![e_var("__elephc_sent_file"), e_var("__elephc_sent_line")]),
            vec![
                s_expr(e_call("__elephc_web_trigger_error", vec![
                    e_binop(e_binop(e_binop(e_binop(
                        e_str(message_head),
                        BinOp::Concat, e_var("__elephc_sent_file")),
                        BinOp::Concat, e_str(":")),
                        BinOp::Concat, e_cast(CastType::String, e_var("__elephc_sent_line"))),
                        BinOp::Concat, e_str(message_tail)),
                    e_const("E_WARNING"),
                ])),
                on_refuse,
            ],
            vec![],
            None,
        ),
    ]
}

const HEADERS_SENT_HEAD: &str = "Cannot modify header information - headers already sent by (output started at ";

/// `__elephc_emit_cookie` — transcribed from the PHP form.
fn decl_fn_elephc_emit_cookie() -> Stmt {
    function("__elephc_emit_cookie")
        .param_untyped("name")
        .param_untyped("value")
        .param_untyped("expires")
        .param_untyped("path")
        .param_untyped("domain")
        .param_untyped("secure")
        .param_untyped("httponly")
        .body(vec![
            // The third argument is php's `expires_or_options`.
            s_assign("__elephc_ck_exp", e_int(0)),
            s_assign("__elephc_ck_ss", e_str("")),
            s_if(
                e_call("is_array", vec![e_var("expires")]),
                vec![
                    s_assign("__elephc_ck_o", e_var("expires")),
                    cookie_option("__elephc_ck_exp", "expires", CastType::Int),
                    cookie_option("path", "path", CastType::String),
                    cookie_option("domain", "domain", CastType::String),
                    cookie_option("secure", "secure", CastType::Bool),
                    cookie_option("httponly", "httponly", CastType::Bool),
                    cookie_option("__elephc_ck_ss", "samesite", CastType::String),
                ],
                vec![],
                Some(vec![s_assign("__elephc_ck_exp", e_cast(CastType::Int, e_var("expires")))]),
            ),
            // php spells a removal `deleted`, expired one second into the epoch.
            s_if(
                e_binop(e_cast(CastType::String, e_var("value")), BinOp::StrictEq, e_str("")),
                vec![
                    s_assign("value", e_str("deleted")),
                    s_assign("__elephc_ck_exp", e_int(1)),
                ],
                vec![],
                None,
            ),
            s_assign("c", e_binop(e_binop(e_var("name"), BinOp::Concat, e_str("=")), BinOp::Concat, e_var("value"))),
            s_if(
                e_binop(e_var("__elephc_ck_exp"), BinOp::NotEq, e_int(0)),
                vec![
                    s_assign("c", e_binop(e_binop(e_binop(e_var("c"), BinOp::Concat, e_str("; expires=")), BinOp::Concat, e_call("gmdate", vec![e_str("D, d M Y H:i:s"), e_var("__elephc_ck_exp")])), BinOp::Concat, e_str(" GMT"))),
                    s_assign("c", e_binop(e_binop(e_var("c"), BinOp::Concat, e_str("; Max-Age=")), BinOp::Concat, e_call("max", vec![e_int(0), e_binop(e_var("__elephc_ck_exp"), BinOp::Sub, e_call("time", vec![]))]))),
                ],
                vec![],
                None,
            ),
            s_if(
                e_binop(e_var("path"), BinOp::StrictNotEq, e_str("")),
                vec![
                    s_assign("c", e_binop(e_binop(e_var("c"), BinOp::Concat, e_str("; path=")), BinOp::Concat, e_var("path"))),
                ],
                vec![],
                None,
            ),
            s_if(
                e_binop(e_var("domain"), BinOp::StrictNotEq, e_str("")),
                vec![
                    s_assign("c", e_binop(e_binop(e_var("c"), BinOp::Concat, e_str("; domain=")), BinOp::Concat, e_var("domain"))),
                ],
                vec![],
                None,
            ),
            s_if(
                e_var("secure"),
                vec![
                    s_assign("c", e_binop(e_var("c"), BinOp::Concat, e_str("; secure"))),
                ],
                vec![],
                None,
            ),
            s_if(
                e_var("httponly"),
                vec![
                    s_assign("c", e_binop(e_var("c"), BinOp::Concat, e_str("; HttpOnly"))),
                ],
                vec![],
                None,
            ),
            s_if(
                e_binop(e_var("__elephc_ck_ss"), BinOp::StrictNotEq, e_str("")),
                vec![
                    s_assign("c", e_binop(e_binop(e_var("c"), BinOp::Concat, e_str("; SameSite=")), BinOp::Concat, e_var("__elephc_ck_ss"))),
                ],
                vec![],
                None,
            ),
            s_expr(e_call("header", vec![e_binop(e_str("Set-Cookie: "), BinOp::Concat, e_var("c")), e_bool(false)])),
            s_return(e_bool(true)),
        ])
        .build()
}

/// `if (isset($o[$key])) { $target = (cast) $o[$key]; }`, for one `setcookie()` option.
fn cookie_option(target: &str, key: &str, cast: CastType) -> Stmt {
    s_if(
        e_call("isset", vec![e_index(e_var("__elephc_ck_o"), e_str(key))]),
        vec![s_assign(target, e_cast(cast, e_index(e_var("__elephc_ck_o"), e_str(key))))],
        vec![],
        None,
    )
}


/// `setcookie` — transcribed from the PHP form.
fn decl_fn_setcookie() -> Stmt {
    function("setcookie")
        .param_untyped("name")
        .param_untyped_default("value", e_str(""))
        .param_untyped_default("expires", e_int(0))
        .param_untyped_default("path", e_str(""))
        .param_untyped_default("domain", e_str(""))
        .param_untyped_default("secure", e_bool(false))
        .param_untyped_default("httponly", e_bool(false))
        .body({
            let mut body = headers_sent_refusal(HEADERS_SENT_HEAD, ")", s_return(e_bool(false)));
            body.push(s_return(e_call("__elephc_emit_cookie", vec![e_var("name"), e_call("rawurlencode", vec![e_var("value")]), e_var("expires"), e_var("path"), e_var("domain"), e_var("secure"), e_var("httponly")])));
            body
        })
        .build()
}

/// `request_parse_body()` -- php 8.4: parses the request body of a non-POST request (PUT, PATCH,
/// DELETE, QUERY) the way php fills `$_POST` / `$_FILES` for a POST, and returns `[$post, $files]`.
/// A body of any other content type, or none, throws `RequestParseBodyException`. php leaves
/// `$_POST` empty for these methods, so symfony/http-foundation's `Request::createFromGlobals()`
/// calls this for every one of them.
fn decl_fn_request_parse_body() -> Stmt {
    function("request_parse_body")
        .param_untyped_default("options", e_null())
        .body(vec![
            s_assign("__elephc_ct", e_ternary(e_call("isset", vec![e_index(e_var("_SERVER"), e_str("CONTENT_TYPE"))]), e_index(e_var("_SERVER"), e_str("CONTENT_TYPE")), e_str(""))),
            s_assign("__elephc_post", e_array(vec![])),
            s_assign("__elephc_files", e_array(vec![])),
            s_if(
                e_binop(e_var("__elephc_ct"), BinOp::StrictEq, e_str("")),
                vec![s_throw(e_new("RequestParseBodyException", vec![e_str("Request does not provide a content type")]))],
                vec![],
                None,
            ),
            s_if(
                e_binop(e_call("strpos", vec![e_call("strtoupper", vec![e_var("__elephc_ct")]), e_str("APPLICATION/X-WWW-FORM-URLENCODED")]), BinOp::StrictNotEq, e_bool(false)),
                vec![
                    s_assign("__elephc_body_len", e_call("elephc_web_body_len", vec![])),
                    s_assign("__elephc_body", e_str("")),
                    s_if(
                        e_binop(e_var("__elephc_body_len"), BinOp::Gt, e_int(0)),
                        vec![s_assign("__elephc_body", e_call("__elephc_ptr_read_string", vec![e_call("elephc_web_body_ptr", vec![]), e_var("__elephc_body_len")]))],
                        vec![],
                        None,
                    ),
                    s_if(
                        e_binop(e_binop(e_index(e_var("_SERVER"), e_str("REQUEST_METHOD")), BinOp::StrictNotEq, e_str("POST")), BinOp::And, e_binop(e_var("__elephc_body"), BinOp::StrictNotEq, e_str(""))),
                        vec![
                            s_if(
                                e_binop(e_call("strpos", vec![e_var("__elephc_body"), e_str("\0")]), BinOp::StrictNotEq, e_bool(false)),
                                vec![
                                    s_assign("__elephc_body", e_call("str_replace", vec![e_str("\0"), e_str("%00"), e_var("__elephc_body")])),
                                ],
                                vec![],
                                None,
                            ),
                            s_expr(e_call("elephc_web_input_exceeded", vec![e_call("__elephc_parse_str", vec![e_var("__elephc_body"), e_var("__elephc_post")])])),
                        ],
                        vec![],
                        None,
                    ),
                    s_return(e_array(vec![e_var("__elephc_post"), e_var("__elephc_files")])),
                ],
                vec![],
                None,
            ),
            s_if(
                e_binop(e_call("strpos", vec![e_call("strtoupper", vec![e_var("__elephc_ct")]), e_str("MULTIPART/FORM-DATA")]), BinOp::StrictNotEq, e_bool(false)),
                vec![
                    s_if(
                        e_binop(e_index(e_var("_SERVER"), e_str("REQUEST_METHOD")), BinOp::StrictNotEq, e_str("POST")),
                        vec![
                            s_assign("__elephc_mpq", e_call("elephc_web_multipart_query", vec![])),
                            s_if(
                                e_binop(e_var("__elephc_mpq"), BinOp::StrictNotEq, e_str("")),
                                vec![
                                    s_assign("__elephc_pp", e_array(vec![])),
                                    s_expr(e_call("elephc_web_input_exceeded", vec![e_call("__elephc_parse_str", vec![e_var("__elephc_mpq"), e_var("__elephc_pp")])])),
                                    s_assign("__elephc_post", e_var("__elephc_pp")),
                                ],
                                vec![],
                                None,
                            ),
                            s_assign("__elephc_mpj", e_call("elephc_web_files_json", vec![])),
                            s_if(
                                e_binop(e_var("__elephc_mpj"), BinOp::StrictNotEq, e_str("")),
                                vec![
                                    s_assign("__elephc_mpf", e_call("json_decode", vec![e_var("__elephc_mpj"), e_bool(true), e_call("elephc_web_files_depth", vec![])])),
                                    s_foreach(e_var("__elephc_mpf"), Some("__elephc_mpk"), "__elephc_mpe", vec![
                                        s_array_assign("__elephc_files", e_var("__elephc_mpk"), e_var("__elephc_mpe")),
                                    ]),
                                ],
                                vec![],
                                None,
                            ),
                        ],
                        vec![],
                        None,
                    ),
                    s_return(e_array(vec![e_var("__elephc_post"), e_var("__elephc_files")])),
                ],
                vec![],
                None,
            ),
            s_throw(e_new("RequestParseBodyException", vec![e_binop(e_binop(e_str("Content-Type \""), BinOp::Concat, e_call("strtolower", vec![e_call("trim", vec![e_call("strstr", vec![e_binop(e_var("__elephc_ct"), BinOp::Concat, e_str(";")), e_str(";"), e_bool(true)])])])), BinOp::Concat, e_str("\" is not supported"))])),
        ])
        .build()
}

/// `setrawcookie` — transcribed from the PHP form.
fn decl_fn_setrawcookie() -> Stmt {
    function("setrawcookie")
        .param_untyped("name")
        .param_untyped_default("value", e_str(""))
        .param_untyped_default("expires", e_int(0))
        .param_untyped_default("path", e_str(""))
        .param_untyped_default("domain", e_str(""))
        .param_untyped_default("secure", e_bool(false))
        .param_untyped_default("httponly", e_bool(false))
        .body({
            let mut body = headers_sent_refusal(HEADERS_SENT_HEAD, ")", s_return(e_bool(false)));
            body.push(s_return(e_call("__elephc_emit_cookie", vec![e_var("name"), e_var("value"), e_var("expires"), e_var("path"), e_var("domain"), e_var("secure"), e_var("httponly")])));
            body
        })
        .build()
}

/// `bootstrap 36` — transcribed from the PHP form.
fn decl_stmt_bootstrap_36() -> Stmt {
    interface("SessionHandlerInterface")
        .method(
            method("open")
                .param("path", TypeExpr::Str)
                .param("name", TypeExpr::Str)
                .returns(TypeExpr::Bool),
        )
        .method(
            method("close")
                .returns(TypeExpr::Bool),
        )
        .method(
            method("read")
                .param("id", TypeExpr::Str)
                .returns(t_union(vec![TypeExpr::Str, TypeExpr::False])),
        )
        .method(
            method("write")
                .param("id", TypeExpr::Str)
                .param("data", TypeExpr::Str)
                .returns(TypeExpr::Bool),
        )
        .method(
            method("destroy")
                .param("id", TypeExpr::Str)
                .returns(TypeExpr::Bool),
        )
        .method(
            method("gc")
                .param("max_lifetime", TypeExpr::Int)
                .returns(t_union(vec![TypeExpr::Int, TypeExpr::False])),
        )
        .build()
}

/// `bootstrap 37` — transcribed from the PHP form.
fn decl_stmt_bootstrap_37() -> Stmt {
    interface("SessionIdInterface")
        .method(
            method("create_sid")
                .returns(TypeExpr::Str),
        )
        .build()
}

/// `bootstrap 38` — transcribed from the PHP form.
fn decl_stmt_bootstrap_38() -> Stmt {
    interface("SessionUpdateTimestampHandlerInterface")
        .method(
            method("validateId")
                .param("id", TypeExpr::Str)
                .returns(TypeExpr::Bool),
        )
        .method(
            method("updateTimestamp")
                .param("id", TypeExpr::Str)
                .param("data", TypeExpr::Str)
                .returns(TypeExpr::Bool),
        )
        .build()
}

/// `__elephc_session_stage_bytes` — transcribed from the PHP form.
fn decl_fn_elephc_session_stage_bytes() -> Stmt {
    function("__elephc_session_stage_bytes")
        .param("data", TypeExpr::Str)
        .returns(t_ptr())
        .body(vec![
            s_assign("__elephc_sb_len", e_call("strlen", vec![e_var("data")])),
            s_assign("__elephc_sb_ptr", e_call("elephc_web_session_data_stage", vec![e_var("__elephc_sb_len")])),
            s_if(
                e_binop(e_var("__elephc_sb_len"), BinOp::Gt, e_int(0)),
                vec![
                    s_expr(e_call("__elephc_ptr_write_string", vec![e_var("__elephc_sb_ptr"), e_var("data")])),
                ],
                vec![],
                None,
            ),
            s_return(e_var("__elephc_sb_ptr")),
        ])
        .build()
}

/// `__elephc_session_copy_bytes` — transcribed from the PHP form.
fn decl_fn_elephc_session_copy_bytes() -> Stmt {
    function("__elephc_session_copy_bytes")
        .param("data", t_ptr())
        .param("len", TypeExpr::Int)
        .returns(TypeExpr::Str)
        .body(vec![
            s_if(
                e_binop(e_var("len"), BinOp::StrictEq, e_int(0)),
                vec![
                    s_return(e_str("")),
                ],
                vec![],
                None,
            ),
            s_return(e_call("str_repeat", vec![e_call("__elephc_ptr_read_string", vec![e_var("data"), e_var("len")]), e_int(1)])),
        ])
        .build()
}

/// `__elephc_session_read_file` — transcribed from the PHP form.
fn decl_fn_elephc_session_read_file() -> Stmt {
    function("__elephc_session_read_file")
        .param("id", TypeExpr::Str)
        .param("save_path", TypeExpr::Str)
        .param("read_and_close", TypeExpr::Int)
        .returns(TypeExpr::Str)
        .body(vec![
            s_assign("__elephc_rf_ptr", e_call("elephc_web_session_read_bytes", vec![e_var("id"), e_var("save_path"), e_var("read_and_close")])),
            s_assign("__elephc_rf_len", e_call("elephc_web_session_data_len", vec![])),
            s_return(e_call("__elephc_session_copy_bytes", vec![e_var("__elephc_rf_ptr"), e_var("__elephc_rf_len")])),
        ])
        .build()
}

/// `__elephc_session_write_file` — transcribed from the PHP form.
fn decl_fn_elephc_session_write_file() -> Stmt {
    function("__elephc_session_write_file")
        .param("id", TypeExpr::Str)
        .param("save_path", TypeExpr::Str)
        .param("data", TypeExpr::Str)
        .returns(TypeExpr::Int)
        .body(vec![
            s_assign("__elephc_wf_len", e_call("strlen", vec![e_var("data")])),
            s_assign("__elephc_wf_ptr", e_call("__elephc_session_stage_bytes", vec![e_var("data")])),
            s_return(e_call("elephc_web_session_write_bytes", vec![e_var("id"), e_var("save_path"), e_var("__elephc_wf_ptr"), e_var("__elephc_wf_len")])),
        ])
        .build()
}

/// `__elephc_session_snapshot_bytes` — transcribed from the PHP form.
fn decl_fn_elephc_session_snapshot_bytes() -> Stmt {
    function("__elephc_session_snapshot_bytes")
        .returns(TypeExpr::Str)
        .body(vec![
            s_assign("__elephc_snap_ptr", e_call("elephc_web_session_snapshot_bytes", vec![])),
            s_assign("__elephc_snap_len", e_call("elephc_web_session_data_len", vec![])),
            s_return(e_call("__elephc_session_copy_bytes", vec![e_var("__elephc_snap_ptr"), e_var("__elephc_snap_len")])),
        ])
        .build()
}

/// `__elephc_session_entry_count` — transcribed from the PHP form.
fn decl_fn_elephc_session_entry_count() -> Stmt {
    function("__elephc_session_entry_count")
        .param("data", TypeExpr::Str)
        .param("binary", TypeExpr::Bool)
        .returns(TypeExpr::Int)
        .body(vec![
            s_assign("__elephc_ec_len", e_call("strlen", vec![e_var("data")])),
            s_assign("__elephc_ec_ptr", e_call("__elephc_session_stage_bytes", vec![e_var("data")])),
            s_if(
                e_var("binary"),
                vec![
                    s_return(e_call("elephc_web_session_count_entries_bin_bytes", vec![e_var("__elephc_ec_ptr"), e_var("__elephc_ec_len")])),
                ],
                vec![],
                None,
            ),
            s_return(e_call("elephc_web_session_count_entries_bytes", vec![e_var("__elephc_ec_ptr"), e_var("__elephc_ec_len")])),
        ])
        .build()
}

/// `__elephc_session_entry_bytes` — transcribed from the PHP form.
fn decl_fn_elephc_session_entry_bytes() -> Stmt {
    function("__elephc_session_entry_bytes")
        .param("data", TypeExpr::Str)
        .param("idx", TypeExpr::Int)
        .param("value", TypeExpr::Bool)
        .param("binary", TypeExpr::Bool)
        .returns(TypeExpr::Str)
        .body(vec![
            s_assign("__elephc_eb_len", e_call("strlen", vec![e_var("data")])),
            s_assign("__elephc_eb_ptr", e_call("__elephc_session_stage_bytes", vec![e_var("data")])),
            s_if(
                e_var("binary"),
                vec![
                    s_if(
                        e_var("value"),
                        vec![
                            s_assign("__elephc_eb_out", e_call("elephc_web_session_entry_value_bin_bytes", vec![e_var("__elephc_eb_ptr"), e_var("__elephc_eb_len"), e_var("idx")])),
                            s_return(e_call("__elephc_session_copy_bytes", vec![e_var("__elephc_eb_out"), e_call("elephc_web_session_data_len", vec![])])),
                        ],
                        vec![],
                        None,
                    ),
                    s_assign("__elephc_eb_out", e_call("elephc_web_session_entry_key_bin_bytes", vec![e_var("__elephc_eb_ptr"), e_var("__elephc_eb_len"), e_var("idx")])),
                    s_return(e_call("__elephc_session_copy_bytes", vec![e_var("__elephc_eb_out"), e_call("elephc_web_session_data_len", vec![])])),
                ],
                vec![],
                None,
            ),
            s_if(
                e_var("value"),
                vec![
                    s_assign("__elephc_eb_out", e_call("elephc_web_session_entry_value_bytes", vec![e_var("__elephc_eb_ptr"), e_var("__elephc_eb_len"), e_var("idx")])),
                    s_return(e_call("__elephc_session_copy_bytes", vec![e_var("__elephc_eb_out"), e_call("elephc_web_session_data_len", vec![])])),
                ],
                vec![],
                None,
            ),
            s_assign("__elephc_eb_out", e_call("elephc_web_session_entry_key_bytes", vec![e_var("__elephc_eb_ptr"), e_var("__elephc_eb_len"), e_var("idx")])),
            s_return(e_call("__elephc_session_copy_bytes", vec![e_var("__elephc_eb_out"), e_call("elephc_web_session_data_len", vec![])])),
        ])
        .build()
}

/// `SessionHandler` — transcribed from the PHP form.
fn decl_class_sessionhandler() -> Stmt {
    class("SessionHandler")
        .implements("SessionHandlerInterface")
        .implements("SessionIdInterface")
        .method(
            method("open")
                .param("path", TypeExpr::Str)
                .param("name", TypeExpr::Str)
                .returns(TypeExpr::Bool)
                .body(vec![
                    s_expr(e_call("elephc_web_session_set_save_path", vec![e_var("path")])),
                    s_expr(e_call("elephc_web_session_set_name", vec![e_var("name")])),
                    s_return(e_bool(true)),
                ]),
        )
        .method(
            method("close")
                .returns(TypeExpr::Bool)
                .body(vec![
                    s_return(e_binop(e_call("elephc_web_session_abort", vec![e_call("elephc_web_session_get_id", vec![]), e_call("elephc_web_session_get_save_path", vec![])]), BinOp::StrictEq, e_int(1))),
                ]),
        )
        .method(
            method("read")
                .param("id", TypeExpr::Str)
                .returns(t_union(vec![TypeExpr::Str, TypeExpr::False]))
                .body(vec![
                    s_return(e_call("__elephc_session_read_file", vec![e_var("id"), e_call("elephc_web_session_get_save_path", vec![]), e_int(0)])),
                ]),
        )
        .method(
            method("write")
                .param("id", TypeExpr::Str)
                .param("data", TypeExpr::Str)
                .returns(TypeExpr::Bool)
                .body(vec![
                    s_return(e_binop(e_call("__elephc_session_write_file", vec![e_var("id"), e_call("elephc_web_session_get_save_path", vec![]), e_var("data")]), BinOp::StrictEq, e_int(1))),
                ]),
        )
        .method(
            method("destroy")
                .param("id", TypeExpr::Str)
                .returns(TypeExpr::Bool)
                .body(vec![
                    s_return(e_binop(e_call("elephc_web_session_destroy", vec![e_var("id"), e_call("elephc_web_session_get_save_path", vec![])]), BinOp::StrictEq, e_int(1))),
                ]),
        )
        .method(
            method("gc")
                .param("max_lifetime", TypeExpr::Int)
                .returns(t_union(vec![TypeExpr::Int, TypeExpr::False]))
                .body(vec![
                    s_return(e_call("elephc_web_session_gc", vec![e_call("elephc_web_session_get_save_path", vec![]), e_var("max_lifetime")])),
                ]),
        )
        .method(
            method("create_sid")
                .returns(TypeExpr::Str)
                .body(vec![
                    s_return(e_call("elephc_web_session_create_id", vec![e_str("")])),
                ]),
        )
        .build()
}

/// `__ElephcSessionState` — transcribed from the PHP form.
fn decl_class_elephcsessionstate() -> Stmt {
    class("__ElephcSessionState")
        .static_prop("handler", t_nullable(t_class("SessionHandlerInterface")), Some(e_null()))
        .static_prop("shutdown", TypeExpr::Bool, Some(e_bool(true)))
        .static_prop("snapshot", TypeExpr::Str, Some(e_str("")))
        .static_prop("snapshotValid", TypeExpr::Bool, Some(e_bool(false)))
        .static_prop("sendCookie", TypeExpr::Bool, Some(e_bool(false)))
        // Session ini entries changed (or targeted by a failed runtime change) in this
        // request. php-src's `zend_restore_ini_entry_cb()` calls a modify handler only
        // when the entry is marked modified, so `ini_restore('session.name')` is a
        // no-op until something tried to change that entry.
        .static_prop("modifiedIni", t_array(), Some(e_array(vec![])))
        .build()
}

/// `__ElephcCallableSessionHandler` — transcribed from the PHP form.
fn decl_class_elephccallablesessionhandler() -> Stmt {
    class("__ElephcCallableSessionHandler")
        .implements("SessionHandlerInterface")
        .implements("SessionIdInterface")
        .implements("SessionUpdateTimestampHandlerInterface")
        .prop("openCb", t_mixed(), None)
        .prop("closeCb", t_mixed(), None)
        .prop("readCb", t_mixed(), None)
        .prop("writeCb", t_mixed(), None)
        .prop("destroyCb", t_mixed(), None)
        .prop("gcCb", t_mixed(), None)
        .prop("createSidCb", t_mixed(), None)
        .prop("validateIdCb", t_mixed(), None)
        .prop("updateTimestampCb", t_mixed(), None)
        .method(
            method("__construct")
                .param("open", t_mixed())
                .param("close", t_mixed())
                .param("read", t_mixed())
                .param("write", t_mixed())
                .param("destroy", t_mixed())
                .param("gc", t_mixed())
                .param("create_sid", t_mixed())
                .param("validate_id", t_mixed())
                .param("update_timestamp", t_mixed())
                .body(vec![
                    s_prop_assign(e_this(), "openCb", e_var("open")),
                    s_prop_assign(e_this(), "closeCb", e_var("close")),
                    s_prop_assign(e_this(), "readCb", e_var("read")),
                    s_prop_assign(e_this(), "writeCb", e_var("write")),
                    s_prop_assign(e_this(), "destroyCb", e_var("destroy")),
                    s_prop_assign(e_this(), "gcCb", e_var("gc")),
                    s_prop_assign(e_this(), "createSidCb", e_var("create_sid")),
                    s_prop_assign(e_this(), "validateIdCb", e_var("validate_id")),
                    s_prop_assign(e_this(), "updateTimestampCb", e_var("update_timestamp")),
                ]),
        )
        .method(
            method("open")
                .param("path", TypeExpr::Str)
                .param("name", TypeExpr::Str)
                .returns(TypeExpr::Bool)
                .body(vec![
                    s_return(e_cast(CastType::Bool, e_call("call_user_func", vec![e_this_prop("openCb"), e_var("path"), e_var("name")]))),
                ]),
        )
        .method(
            method("close")
                .returns(TypeExpr::Bool)
                .body(vec![
                    s_return(e_cast(CastType::Bool, e_call("call_user_func", vec![e_this_prop("closeCb")]))),
                ]),
        )
        .method(
            method("read")
                .param("id", TypeExpr::Str)
                .returns(t_union(vec![TypeExpr::Str, TypeExpr::False]))
                .body(vec![
                    s_assign("__elephc_r", e_call("call_user_func", vec![e_this_prop("readCb"), e_var("id")])),
                    s_if(
                        e_binop(e_var("__elephc_r"), BinOp::StrictEq, e_bool(false)),
                        vec![
                            s_return(e_bool(false)),
                        ],
                        vec![],
                        None,
                    ),
                    s_return(e_cast(CastType::String, e_var("__elephc_r"))),
                ]),
        )
        .method(
            method("write")
                .param("id", TypeExpr::Str)
                .param("data", TypeExpr::Str)
                .returns(TypeExpr::Bool)
                .body(vec![
                    s_return(e_cast(CastType::Bool, e_call("call_user_func", vec![e_this_prop("writeCb"), e_var("id"), e_var("data")]))),
                ]),
        )
        .method(
            method("destroy")
                .param("id", TypeExpr::Str)
                .returns(TypeExpr::Bool)
                .body(vec![
                    s_return(e_cast(CastType::Bool, e_call("call_user_func", vec![e_this_prop("destroyCb"), e_var("id")]))),
                ]),
        )
        .method(
            method("gc")
                .param("max_lifetime", TypeExpr::Int)
                .returns(t_union(vec![TypeExpr::Int, TypeExpr::False]))
                .body(vec![
                    s_assign("__elephc_g", e_call("call_user_func", vec![e_this_prop("gcCb"), e_var("max_lifetime")])),
                    s_if(
                        e_binop(e_var("__elephc_g"), BinOp::StrictEq, e_bool(false)),
                        vec![
                            s_return(e_bool(false)),
                        ],
                        vec![],
                        None,
                    ),
                    s_return(e_cast(CastType::Int, e_var("__elephc_g"))),
                ]),
        )
        .method(
            method("create_sid")
                .returns(TypeExpr::Str)
                .body(vec![
                    s_assign("__elephc_c", e_this_prop("createSidCb")),
                    s_if(
                        e_binop(e_var("__elephc_c"), BinOp::StrictNotEq, e_null()),
                        vec![
                            s_return(e_cast(CastType::String, e_call("call_user_func", vec![e_var("__elephc_c")]))),
                        ],
                        vec![],
                        None,
                    ),
                    s_return(e_call("elephc_web_session_create_id", vec![e_str("")])),
                ]),
        )
        .method(
            method("validateId")
                .param("id", TypeExpr::Str)
                .returns(TypeExpr::Bool)
                .body(vec![
                    s_assign("__elephc_vc", e_this_prop("validateIdCb")),
                    s_if(
                        e_binop(e_var("__elephc_vc"), BinOp::StrictNotEq, e_null()),
                        vec![
                            s_return(e_cast(CastType::Bool, e_call("call_user_func", vec![e_var("__elephc_vc"), e_var("id")]))),
                        ],
                        vec![],
                        None,
                    ),
                    s_return(e_bool(true)),
                ]),
        )
        .method(
            method("updateTimestamp")
                .param("id", TypeExpr::Str)
                .param("data", TypeExpr::Str)
                .returns(TypeExpr::Bool)
                .body(vec![
                    s_assign("__elephc_uc", e_this_prop("updateTimestampCb")),
                    s_if(
                        e_binop(e_var("__elephc_uc"), BinOp::StrictNotEq, e_null()),
                        vec![
                            s_return(e_cast(CastType::Bool, e_call("call_user_func", vec![e_var("__elephc_uc"), e_var("id"), e_var("data")]))),
                        ],
                        vec![],
                        None,
                    ),
                    s_return(e_cast(CastType::Bool, e_call("call_user_func", vec![e_this_prop("writeCb"), e_var("id"), e_var("data")]))),
                ]),
        )
        .build()
}

// `error_log()` used to sit here. It is NOT a `--web` surface: PHP declares it in every
// SAPI, and off `--web` elephc answered it with the registry builtin
// (`src/builtins/system/error_log.rs`), which writes to stderr and IGNORES `$message_type`
// — so `error_log($m, 3, $file)` silently logged to the console instead of the file. The
// body moved to `crate::error_handling_prelude` with the rest of PHP's error surface, which
// `declarations()` splices in below and the non-`--web` path injects pay-for-use.

// `__elephc_shutdown_function_state()` and `register_shutdown_function()` used to sit here.
// They are NOT a `--web` surface either: php declares `register_shutdown_function()` in every
// SAPI, and a plain CLI build had none of it (`Call to undefined function
// register_shutdown_function()`). The bodies moved to `crate::error_handling_prelude`, which
// `declarations()` splices in below and the non-`--web` path injects pay-for-use, together
// with the zero-argument `__elephc_shutdown_run()` entry that codegen calls by symbol at every
// process-exit site.

/// Splices every top-level `Synthetic` group of a function body into its statement list: the
/// group only bundles one helper's statements, and printing a prelude to source (the round-trip
/// oracle) writes them flat.
fn flatten_groups(body: Vec<Stmt>) -> Vec<Stmt> {
    body.into_iter()
        .flat_map(|stmt| match stmt.kind {
            crate::parser::ast::StmtKind::Synthetic(inner) => inner,
            _ => vec![stmt],
        })
        .collect()
}

/// php's refusal to change a session setting once output has been sent:
/// `fn(): <what> cannot be changed after headers have already been sent (sent from FILE on line N)`
/// and `false`, when `$arg` is given (a read still answers).
///
/// A function body lists three statements one after another (`late_header_guard_file()`,
/// `late_header_guard_line()`, then this `if`), because a grouped statement would print and parse
/// back as separate ones.
fn late_header_guard(function: &str, what: &str, arg: &str) -> Stmt {
    {
        {
            s_if(
                e_binop(
                    e_binop(e_var(arg), BinOp::StrictNotEq, e_null()),
                    BinOp::And,
                    e_call("headers_sent", vec![e_var("__elephc_sent_file"), e_var("__elephc_sent_line")]),
                ),
                vec![
                    s_expr(e_call("__elephc_web_trigger_error", vec![
                        e_binop(e_binop(e_binop(e_binop(
                            e_str(&format!("{function}(): {what} cannot be changed after headers have already been sent (sent from ")),
                            BinOp::Concat, e_var("__elephc_sent_file")),
                            BinOp::Concat, e_str(" on line ")),
                            BinOp::Concat, e_cast(CastType::String, e_var("__elephc_sent_line"))),
                            BinOp::Concat, e_str(")")),
                        e_const("E_WARNING"),
                    ])),
                    s_return(e_bool(false)),
                ],
                vec![],
                None,
            )
        }
    }
}

/// The local `late_header_guard` fills with the file where output started.
fn late_header_guard_file() -> Stmt {
    s_assign("__elephc_sent_file", e_str(""))
}

/// The local `late_header_guard` fills with the line where output started.
fn late_header_guard_line() -> Stmt {
    s_assign("__elephc_sent_line", e_int(0))
}

/// `__elephc_web_trigger_error`, the name every session diagnostic of the CLI and `--web`
/// profiles raises through. It raises the engine-level diagnostic php itself raises
/// (`__elephc_internal_warning`, whose message prefix selects E_WARNING, E_NOTICE or
/// E_DEPRECATED), so the line reaches the response under display_errors, the user error handler
/// (with php's errno), `error_get_last()` and the log, and `@` and `error_reporting()` silence it.
fn decl_fn_elephc_session_trigger_error() -> Stmt {
    function("__elephc_web_trigger_error")
        .param("message", TypeExpr::Str)
        .param_default("error_level", TypeExpr::Int, e_const("E_NOTICE"))
        .returns(TypeExpr::Bool)
        .body(vec![
            s_assign("__elephc_te_prefix", e_str("Notice")),
            s_if(
                e_binop(
                    e_binop(e_var("error_level"), BinOp::StrictEq, e_const("E_WARNING")),
                    BinOp::Or,
                    e_binop(e_var("error_level"), BinOp::StrictEq, e_const("E_USER_WARNING")),
                ),
                vec![s_assign("__elephc_te_prefix", e_str("Warning"))],
                vec![(
                    e_binop(
                        e_binop(e_var("error_level"), BinOp::StrictEq, e_const("E_DEPRECATED")),
                        BinOp::Or,
                        e_binop(e_var("error_level"), BinOp::StrictEq, e_const("E_USER_DEPRECATED")),
                    ),
                    vec![s_assign("__elephc_te_prefix", e_str("Deprecated"))],
                )],
                None,
            ),
            s_expr(e_call(
                "__elephc_internal_warning",
                vec![e_binop(
                    e_binop(
                        e_binop(e_var("__elephc_te_prefix"), BinOp::Concat, e_str(": ")),
                        BinOp::Concat,
                        e_var("message"),
                    ),
                    BinOp::Concat,
                    e_str("\n"),
                )],
            )),
            s_return(e_bool(true)),
        ])
        .build()
}

/// `__elephc_session_start_option_known` — transcribed from the PHP form.
fn decl_fn_elephc_session_start_option_known() -> Stmt {
    function("__elephc_session_start_option_known")
        .param("key", TypeExpr::Str)
        .returns(TypeExpr::Bool)
        .body(vec![
            s_if(
                e_binop(e_var("key"), BinOp::StrictEq, e_str("cookie_partitioned")),
                vec![
                    s_return(e_binop(e_call("__elephc_php_version_id", vec![]), BinOp::GtEq, e_int(80500))),
                ],
                vec![],
                None,
            ),
            s_foreach(e_array(vec![e_str("name"), e_str("save_path"), e_str("read_and_close"), e_str("cookie_lifetime"), e_str("cookie_path"), e_str("cookie_domain"), e_str("cookie_secure"), e_str("cookie_httponly"), e_str("cookie_samesite"), e_str("cache_limiter"), e_str("cache_expire"), e_str("use_strict_mode"), e_str("serialize_handler"), e_str("gc_probability"), e_str("gc_divisor"), e_str("gc_maxlifetime"), e_str("sid_length"), e_str("sid_bits_per_character"), e_str("referer_check"), e_str("use_cookies"), e_str("use_only_cookies"), e_str("lazy_write"), e_str("use_trans_sid"), e_str("trans_sid_tags"), e_str("trans_sid_hosts")]), None, "__elephc_known_option", vec![
                s_if(
                    e_binop(e_var("key"), BinOp::StrictEq, e_var("__elephc_known_option")),
                    vec![
                        s_return(e_bool(true)),
                    ],
                    vec![],
                    None,
                ),
            ]),
            s_return(e_bool(false)),
        ])
        .build()
}

/// `session_start` — transcribed from the PHP form.
fn decl_fn_session_start() -> Stmt {
    function("session_start")
        .param_default("options", t_mixed(), e_array(vec![]))
        .returns(TypeExpr::Bool)
        .body(vec![
            s_if(
                e_not(e_call("is_array", vec![e_var("options")])),
                vec![
                    s_throw(e_new("TypeError", vec![e_str("session_start(): Argument #1 ($options) must be of type array")])),
                ],
                vec![],
                None,
            ),
            s_assign("status", e_call("elephc_web_session_get_status", vec![])),
            s_if(
                e_binop(e_var("status"), BinOp::StrictEq, e_const("PHP_SESSION_ACTIVE")),
                vec![
                    s_expr(e_call("__elephc_web_trigger_error", vec![e_str("session_start(): Ignoring session_start() because a session is already active"), e_const("E_NOTICE")])),
                    s_return(e_bool(true)),
                ],
                vec![],
                None,
            ),
            s_assign("__elephc_opt_name", e_null()),
            s_assign("__elephc_opt_save_path", e_null()),
            s_assign("__elephc_opt_read_and_close", e_bool(false)),
            s_assign("__elephc_opt_cl", e_null()),
            s_assign("__elephc_opt_cp", e_null()),
            s_assign("__elephc_opt_cd", e_null()),
            s_assign("__elephc_opt_cs", e_null()),
            s_assign("__elephc_opt_cpart", e_null()),
            s_assign("__elephc_opt_ch", e_null()),
            s_assign("__elephc_opt_css", e_null()),
            s_assign("__elephc_opt_cachelim", e_null()),
            s_assign("__elephc_opt_cacheexp", e_null()),
            s_assign("__elephc_opt_strict", e_null()),
            s_assign("__elephc_opt_serialize", e_null()),
            s_assign("__elephc_opt_gcprob", e_null()),
            s_assign("__elephc_opt_gcdiv", e_null()),
            s_assign("__elephc_opt_gcmax", e_null()),
            s_assign("__elephc_opt_sidlen", e_null()),
            s_assign("__elephc_opt_sidbits", e_null()),
            s_assign("__elephc_opt_referer", e_null()),
            s_assign("__elephc_opt_usecookies", e_null()),
            s_assign("__elephc_opt_useonly", e_null()),
            s_assign("__elephc_opt_lazy", e_null()),
            s_assign("__elephc_opt_transsid", e_null()),
            s_assign("__elephc_opt_transtags", e_null()),
            s_assign("__elephc_opt_transhosts", e_null()),
            s_assign("__elephc_use_cookies", e_call("elephc_web_session_get_use_cookies", vec![])),
            // php refuses to start a cookie-based session once output has been sent, naming
            // where the output started (the location `headers_sent()` reports).
            s_assign("__elephc_sent_file", e_str("")),
            s_assign("__elephc_sent_line", e_int(0)),
            s_if(
                e_binop(
                    e_binop(e_var("__elephc_use_cookies"), BinOp::StrictEq, e_int(1)),
                    BinOp::And,
                    e_call("headers_sent", vec![e_var("__elephc_sent_file"), e_var("__elephc_sent_line")]),
                ),
                vec![
                    s_expr(e_call("__elephc_web_trigger_error", vec![
                        e_binop(e_binop(e_binop(e_binop(
                            e_str("session_start(): Session cannot be started after headers have already been sent (sent from "),
                            BinOp::Concat, e_var("__elephc_sent_file")),
                            BinOp::Concat, e_str(" on line ")),
                            BinOp::Concat, e_cast(CastType::String, e_var("__elephc_sent_line"))),
                            BinOp::Concat, e_str(")")),
                        e_const("E_WARNING"),
                    ])),
                    s_return(e_bool(false)),
                ],
                vec![],
                None,
            ),
            s_foreach(e_var("options"), Some("__elephc_ok"), "__elephc_ov", vec![
                s_if(
                    e_call("is_int", vec![e_var("__elephc_ok")]),
                    vec![
                        s_if(
                            e_binop(e_call("__elephc_php_version_id", vec![]), BinOp::GtEq, e_int(80500)),
                            vec![
                                s_throw(e_new("ValueError", vec![e_str("session_start(): Argument #1 ($options) must be of type array with keys as string")])),
                            ],
                            vec![],
                            None,
                        ),
                        s_continue(1),
                    ],
                    vec![],
                    None,
                ),
                s_if(
                    e_binop(e_binop(e_not(e_call("is_string", vec![e_var("__elephc_ov")])), BinOp::And, e_not(e_call("is_int", vec![e_var("__elephc_ov")]))), BinOp::And, e_not(e_call("is_bool", vec![e_var("__elephc_ov")]))),
                    vec![
                        s_throw(e_new("TypeError", vec![e_binop(e_binop(e_str("session_start(): Option \""), BinOp::Concat, e_var("__elephc_ok")), BinOp::Concat, e_str("\" must be of type string|int|bool"))])),
                    ],
                    vec![],
                    None,
                ),
                s_if(
                    e_not(e_call("__elephc_session_start_option_known", vec![e_var("__elephc_ok")])),
                    vec![
                        s_expr(e_call("__elephc_web_trigger_error", vec![e_binop(e_binop(e_str("session_start(): Setting option \""), BinOp::Concat, e_var("__elephc_ok")), BinOp::Concat, e_str("\" failed")), e_const("E_WARNING")])),
                        s_continue(1),
                    ],
                    vec![],
                    None,
                ),
                // php applies each option as an ini change at once: after output (a diagnostic
                // displayed by an earlier option counts), every later option is refused, and an
                // invalid `name` fails where it stands.
                s_if(
                    e_binop(e_var("__elephc_ok"), BinOp::StrictNotEq, e_str("read_and_close")),
                    vec![
                        s_assign("__elephc_sent_file", e_str("")),
                        s_assign("__elephc_sent_line", e_int(0)),
                        s_if(
                            e_call("headers_sent", vec![e_var("__elephc_sent_file"), e_var("__elephc_sent_line")]),
                            vec![
                                s_expr(e_call("__elephc_web_trigger_error", vec![
                                    e_binop(e_binop(e_binop(
                                        e_str("session_start(): Session ini settings cannot be changed after headers have already been sent (sent from "),
                                        BinOp::Concat, e_var("__elephc_sent_file")),
                                        BinOp::Concat, e_str(" on line ")),
                                        BinOp::Concat, e_binop(e_cast(CastType::String, e_var("__elephc_sent_line")), BinOp::Concat, e_str(")"))),
                                    e_const("E_WARNING"),
                                ])),
                                s_expr(e_call("__elephc_web_trigger_error", vec![e_binop(e_binop(e_str("session_start(): Setting option \""), BinOp::Concat, e_var("__elephc_ok")), BinOp::Concat, e_str("\" failed")), e_const("E_WARNING")])),
                                s_continue(1),
                            ],
                            vec![],
                            None,
                        ),
                    ],
                    vec![],
                    None,
                ),
                s_if(
                    e_binop(
                        e_binop(e_var("__elephc_ok"), BinOp::StrictEq, e_str("name")),
                        BinOp::And,
                        e_not(e_call("__elephc_session_name_valid", vec![e_cast(CastType::String, e_var("__elephc_ov"))])),
                    ),
                    vec![
                        s_expr(e_call("__elephc_web_trigger_error", vec![e_binop(e_binop(e_str("session_start(): session.name \""), BinOp::Concat, e_cast(CastType::String, e_var("__elephc_ov"))), BinOp::Concat, e_str("\" must not be numeric, empty, contain null bytes or any of the following characters \"=,;.[ \\t\\r\\n\\013\\014\"")), e_const("E_WARNING")])),
                        s_expr(e_call("__elephc_web_trigger_error", vec![e_str("session_start(): Setting option \"name\" failed"), e_const("E_WARNING")])),
                        s_continue(1),
                    ],
                    vec![],
                    None,
                ),
                s_if(
                    e_binop(e_binop(e_binop(e_binop(e_call("__elephc_php_version_id", vec![]), BinOp::GtEq, e_int(80500)), BinOp::And, e_binop(e_var("__elephc_ok"), BinOp::StrictEq, e_str("read_and_close"))), BinOp::And, e_call("is_string", vec![e_var("__elephc_ov")])), BinOp::And, e_not(e_call("is_numeric", vec![e_var("__elephc_ov")]))),
                    vec![
                        s_throw(e_new("TypeError", vec![e_str("session_start(): Option \"read_and_close\" value must be of type compatible with int")])),
                    ],
                    vec![],
                    None,
                ),
                // PHP 8.5.13 (CVE-2026-115560): applying a session ini setting
                // at runtime is rejected while upload progress is enabled.
                s_if(
                    e_binop(
                        e_binop(
                            e_binop(e_var("__elephc_ok"), BinOp::StrictNotEq, e_str("read_and_close")),
                            BinOp::And,
                            not_url_scanner_trans_sid_option("__elephc_ok", ""),
                        ),
                        BinOp::And,
                        e_binop(e_call("elephc_web_session_get_upload_progress_enabled", vec![]), BinOp::StrictEq, e_int(1)),
                    ),
                    vec![
                        s_throw(e_new("Error", vec![e_str("Session ini settings cannot be changed at runtime when session.upload_progress.enabled is On")])),
                    ],
                    vec![],
                    None,
                ),
                s_if(
                    e_binop(e_var("__elephc_ok"), BinOp::StrictEq, e_str("name")),
                    vec![
                        s_assign("__elephc_opt_name", e_var("__elephc_ov")),
                    ],
                    vec![],
                    None,
                ),
                s_if(
                    e_binop(e_var("__elephc_ok"), BinOp::StrictEq, e_str("save_path")),
                    vec![
                        s_assign("__elephc_opt_save_path", e_var("__elephc_ov")),
                    ],
                    vec![],
                    None,
                ),
                s_if(
                    e_binop(e_var("__elephc_ok"), BinOp::StrictEq, e_str("read_and_close")),
                    vec![
                        s_assign("__elephc_opt_read_and_close", e_var("__elephc_ov")),
                    ],
                    vec![],
                    None,
                ),
                s_if(
                    e_binop(e_var("__elephc_ok"), BinOp::StrictEq, e_str("cookie_lifetime")),
                    vec![
                        s_assign("__elephc_opt_cl", e_var("__elephc_ov")),
                    ],
                    vec![],
                    None,
                ),
                s_if(
                    e_binop(e_var("__elephc_ok"), BinOp::StrictEq, e_str("cookie_path")),
                    vec![
                        s_assign("__elephc_opt_cp", e_var("__elephc_ov")),
                    ],
                    vec![],
                    None,
                ),
                s_if(
                    e_binop(e_var("__elephc_ok"), BinOp::StrictEq, e_str("cookie_domain")),
                    vec![
                        s_assign("__elephc_opt_cd", e_var("__elephc_ov")),
                    ],
                    vec![],
                    None,
                ),
                s_if(
                    e_binop(e_var("__elephc_ok"), BinOp::StrictEq, e_str("cookie_secure")),
                    vec![
                        s_assign("__elephc_opt_cs", e_var("__elephc_ov")),
                    ],
                    vec![],
                    None,
                ),
                s_if(
                    e_binop(e_binop(e_call("__elephc_php_version_id", vec![]), BinOp::GtEq, e_int(80500)), BinOp::And, e_binop(e_var("__elephc_ok"), BinOp::StrictEq, e_str("cookie_partitioned"))),
                    vec![
                        s_assign("__elephc_opt_cpart", e_var("__elephc_ov")),
                    ],
                    vec![],
                    None,
                ),
                s_if(
                    e_binop(e_var("__elephc_ok"), BinOp::StrictEq, e_str("cookie_httponly")),
                    vec![
                        s_assign("__elephc_opt_ch", e_var("__elephc_ov")),
                    ],
                    vec![],
                    None,
                ),
                s_if(
                    e_binop(e_var("__elephc_ok"), BinOp::StrictEq, e_str("cookie_samesite")),
                    vec![
                        s_assign("__elephc_opt_css", e_var("__elephc_ov")),
                    ],
                    vec![],
                    None,
                ),
                s_if(
                    e_binop(e_var("__elephc_ok"), BinOp::StrictEq, e_str("cache_limiter")),
                    vec![
                        s_assign("__elephc_opt_cachelim", e_var("__elephc_ov")),
                    ],
                    vec![],
                    None,
                ),
                s_if(
                    e_binop(e_var("__elephc_ok"), BinOp::StrictEq, e_str("cache_expire")),
                    vec![
                        s_assign("__elephc_opt_cacheexp", e_var("__elephc_ov")),
                    ],
                    vec![],
                    None,
                ),
                s_if(
                    e_binop(e_var("__elephc_ok"), BinOp::StrictEq, e_str("use_strict_mode")),
                    vec![
                        s_assign("__elephc_opt_strict", e_var("__elephc_ov")),
                    ],
                    vec![],
                    None,
                ),
                s_if(
                    e_binop(e_var("__elephc_ok"), BinOp::StrictEq, e_str("serialize_handler")),
                    vec![
                        s_assign("__elephc_opt_serialize", e_var("__elephc_ov")),
                    ],
                    vec![],
                    None,
                ),
                s_if(
                    e_binop(e_var("__elephc_ok"), BinOp::StrictEq, e_str("gc_probability")),
                    vec![
                        s_assign("__elephc_opt_gcprob", e_var("__elephc_ov")),
                    ],
                    vec![],
                    None,
                ),
                s_if(
                    e_binop(e_var("__elephc_ok"), BinOp::StrictEq, e_str("gc_divisor")),
                    vec![
                        s_assign("__elephc_opt_gcdiv", e_var("__elephc_ov")),
                    ],
                    vec![],
                    None,
                ),
                s_if(
                    e_binop(e_var("__elephc_ok"), BinOp::StrictEq, e_str("gc_maxlifetime")),
                    vec![
                        s_assign("__elephc_opt_gcmax", e_var("__elephc_ov")),
                    ],
                    vec![],
                    None,
                ),
                s_if(
                    e_binop(e_var("__elephc_ok"), BinOp::StrictEq, e_str("sid_length")),
                    vec![
                        s_assign("__elephc_opt_sidlen", e_var("__elephc_ov")),
                    ],
                    vec![],
                    None,
                ),
                s_if(
                    e_binop(e_var("__elephc_ok"), BinOp::StrictEq, e_str("sid_bits_per_character")),
                    vec![
                        s_assign("__elephc_opt_sidbits", e_var("__elephc_ov")),
                    ],
                    vec![],
                    None,
                ),
                s_if(
                    e_binop(e_var("__elephc_ok"), BinOp::StrictEq, e_str("referer_check")),
                    vec![
                        s_assign("__elephc_opt_referer", e_var("__elephc_ov")),
                    ],
                    vec![],
                    None,
                ),
                s_if(
                    e_binop(e_var("__elephc_ok"), BinOp::StrictEq, e_str("use_cookies")),
                    vec![
                        s_assign("__elephc_opt_usecookies", e_var("__elephc_ov")),
                    ],
                    vec![],
                    None,
                ),
                s_if(
                    e_binop(e_var("__elephc_ok"), BinOp::StrictEq, e_str("use_only_cookies")),
                    vec![
                        s_assign("__elephc_opt_useonly", e_var("__elephc_ov")),
                    ],
                    vec![],
                    None,
                ),
                s_if(
                    e_binop(e_var("__elephc_ok"), BinOp::StrictEq, e_str("lazy_write")),
                    vec![
                        s_assign("__elephc_opt_lazy", e_var("__elephc_ov")),
                    ],
                    vec![],
                    None,
                ),
                s_if(
                    e_binop(e_var("__elephc_ok"), BinOp::StrictEq, e_str("use_trans_sid")),
                    vec![
                        s_assign("__elephc_opt_transsid", e_var("__elephc_ov")),
                    ],
                    vec![],
                    None,
                ),
                s_if(
                    e_binop(e_var("__elephc_ok"), BinOp::StrictEq, e_str("trans_sid_tags")),
                    vec![
                        s_assign("__elephc_opt_transtags", e_var("__elephc_ov")),
                    ],
                    vec![],
                    None,
                ),
                s_if(
                    e_binop(e_var("__elephc_ok"), BinOp::StrictEq, e_str("trans_sid_hosts")),
                    vec![
                        s_assign("__elephc_opt_transhosts", e_var("__elephc_ov")),
                    ],
                    vec![],
                    None,
                ),
            ]),
            s_if(
                e_binop(e_var("__elephc_opt_name"), BinOp::StrictNotEq, e_null()),
                vec![
                    s_if(
                        e_call("__elephc_session_name_valid", vec![e_cast(CastType::String, e_var("__elephc_opt_name"))]),
                        vec![
                            s_expr(e_call("elephc_web_session_set_name", vec![e_cast(CastType::String, e_var("__elephc_opt_name"))])),
                        ],
                        vec![],
                        Some(vec![
                        s_expr(e_call("__elephc_web_trigger_error", vec![e_str("session_start(): Setting option \"name\" failed"), e_const("E_WARNING")])),
                    ]),
                    ),
                ],
                vec![],
                None,
            ),
            s_if(
                e_binop(e_var("__elephc_opt_save_path"), BinOp::StrictNotEq, e_null()),
                vec![
                    s_expr(e_call("elephc_web_session_set_save_path", vec![e_cast(CastType::String, e_var("__elephc_opt_save_path"))])),
                ],
                vec![],
                None,
            ),
            s_assign("read_and_close", e_int(0)),
            s_if(
                e_binop(e_cast(CastType::Int, e_var("__elephc_opt_read_and_close")), BinOp::Gt, e_int(0)),
                vec![
                    s_assign("read_and_close", e_int(1)),
                ],
                vec![],
                None,
            ),
            s_assign("__elephc_ss_cl", e_call("elephc_web_session_get_cookie_lifetime", vec![])),
            s_assign("__elephc_ss_cp", e_call("elephc_web_session_get_cookie_path", vec![])),
            s_assign("__elephc_ss_cd", e_call("elephc_web_session_get_cookie_domain", vec![])),
            s_assign("__elephc_ss_cs", e_call("elephc_web_session_get_cookie_secure", vec![])),
            s_assign("__elephc_ss_cpart", e_call("elephc_web_session_get_cookie_partitioned", vec![])),
            s_assign("__elephc_ss_ch", e_call("elephc_web_session_get_cookie_httponly", vec![])),
            s_assign("__elephc_ss_css", e_call("elephc_web_session_get_cookie_samesite", vec![])),
            s_if(
                e_binop(e_var("__elephc_opt_cl"), BinOp::StrictNotEq, e_null()),
                vec![
                    s_if(
                        e_binop(e_cast(CastType::Int, e_var("__elephc_opt_cl")), BinOp::GtEq, e_int(0)),
                        vec![
                            s_assign("__elephc_ss_cl", e_cast(CastType::Int, e_var("__elephc_opt_cl"))),
                        ],
                        vec![],
                        Some(vec![
                        s_expr(e_call("__elephc_web_trigger_error", vec![e_str("session_start(): Setting option \"cookie_lifetime\" failed"), e_const("E_WARNING")])),
                    ]),
                    ),
                ],
                vec![],
                None,
            ),
            s_if(
                e_binop(e_var("__elephc_opt_cp"), BinOp::StrictNotEq, e_null()),
                vec![
                    s_assign("__elephc_ss_cp", e_cast(CastType::String, e_var("__elephc_opt_cp"))),
                ],
                vec![],
                None,
            ),
            s_if(
                e_binop(e_var("__elephc_opt_cd"), BinOp::StrictNotEq, e_null()),
                vec![
                    s_assign("__elephc_ss_cd", e_cast(CastType::String, e_var("__elephc_opt_cd"))),
                ],
                vec![],
                None,
            ),
            s_if(
                e_binop(e_var("__elephc_opt_cs"), BinOp::StrictNotEq, e_null()),
                vec![
                    s_assign("__elephc_ss_cs", e_call("__elephc_session_ini_bool", vec![e_var("__elephc_opt_cs")])),
                ],
                vec![],
                None,
            ),
            s_if(
                e_binop(e_var("__elephc_opt_cpart"), BinOp::StrictNotEq, e_null()),
                vec![
                    s_assign("__elephc_ss_cpart", e_call("__elephc_session_ini_bool", vec![e_var("__elephc_opt_cpart")])),
                ],
                vec![],
                None,
            ),
            s_if(
                e_binop(e_var("__elephc_opt_ch"), BinOp::StrictNotEq, e_null()),
                vec![
                    s_assign("__elephc_ss_ch", e_call("__elephc_session_ini_bool", vec![e_var("__elephc_opt_ch")])),
                ],
                vec![],
                None,
            ),
            s_if(
                e_binop(e_binop(e_var("__elephc_opt_css"), BinOp::StrictNotEq, e_null()), BinOp::And, e_binop(e_binop(e_binop(e_binop(e_var("__elephc_opt_css"), BinOp::StrictEq, e_str("")), BinOp::Or, e_binop(e_var("__elephc_opt_css"), BinOp::StrictEq, e_str("Strict"))), BinOp::Or, e_binop(e_var("__elephc_opt_css"), BinOp::StrictEq, e_str("Lax"))), BinOp::Or, e_binop(e_var("__elephc_opt_css"), BinOp::StrictEq, e_str("None")))),
                vec![
                    s_assign("__elephc_ss_css", e_cast(CastType::String, e_var("__elephc_opt_css"))),
                ],
                vec![
                (e_binop(e_var("__elephc_opt_css"), BinOp::StrictNotEq, e_null()), vec![
                    s_expr(e_call("__elephc_web_trigger_error", vec![e_str("session_start(): Setting option \"cookie_samesite\" failed"), e_const("E_WARNING")])),
                ]),
            ],
                None,
            ),
            s_expr(e_call("elephc_web_session_set_cookie_params", vec![e_var("__elephc_ss_cl"), e_var("__elephc_ss_cp"), e_var("__elephc_ss_cd"), e_var("__elephc_ss_cs"), e_var("__elephc_ss_cpart"), e_var("__elephc_ss_ch"), e_var("__elephc_ss_css")])),
            s_if(
                e_binop(e_var("__elephc_opt_cachelim"), BinOp::StrictNotEq, e_null()),
                vec![
                    s_expr(e_call("elephc_web_session_set_cache_limiter", vec![e_cast(CastType::String, e_var("__elephc_opt_cachelim"))])),
                ],
                vec![],
                None,
            ),
            s_if(
                e_binop(e_var("__elephc_opt_cacheexp"), BinOp::StrictNotEq, e_null()),
                vec![
                    s_expr(e_call("elephc_web_session_set_cache_expire", vec![e_cast(CastType::Int, e_var("__elephc_opt_cacheexp"))])),
                ],
                vec![],
                None,
            ),
            s_if(
                e_binop(e_var("__elephc_opt_strict"), BinOp::StrictNotEq, e_null()),
                vec![
                    s_expr(e_call("elephc_web_session_set_strict_mode", vec![e_call("__elephc_session_ini_bool", vec![e_var("__elephc_opt_strict")])])),
                ],
                vec![],
                None,
            ),
            s_if(
                e_binop(e_var("__elephc_opt_serialize"), BinOp::StrictNotEq, e_null()),
                vec![
                    s_if(
                        e_binop(e_binop(e_binop(e_var("__elephc_opt_serialize"), BinOp::StrictEq, e_str("php")), BinOp::Or, e_binop(e_var("__elephc_opt_serialize"), BinOp::StrictEq, e_str("php_serialize"))), BinOp::Or, e_binop(e_var("__elephc_opt_serialize"), BinOp::StrictEq, e_str("php_binary"))),
                        vec![
                            s_expr(e_call("elephc_web_session_set_serialize_handler", vec![e_cast(CastType::String, e_var("__elephc_opt_serialize"))])),
                        ],
                        vec![],
                        Some(vec![
                        s_expr(e_call("__elephc_web_trigger_error", vec![e_str("session_start(): Setting option \"serialize_handler\" failed"), e_const("E_WARNING")])),
                    ]),
                    ),
                ],
                vec![],
                None,
            ),
            s_if(
                e_binop(e_var("__elephc_opt_gcprob"), BinOp::StrictNotEq, e_null()),
                vec![
                    s_if(
                        e_binop(e_binop(e_call("__elephc_php_version_id", vec![]), BinOp::GtEq, e_int(80400)), BinOp::And, e_binop(e_cast(CastType::Int, e_var("__elephc_opt_gcprob")), BinOp::Lt, e_int(0))),
                        vec![
                            s_expr(e_call("__elephc_web_trigger_error", vec![e_str("session_start(): session.gc_probability must be greater than or equal to 0"), e_const("E_WARNING")])),
                            s_expr(e_call("__elephc_web_trigger_error", vec![e_str("session_start(): Setting option \"gc_probability\" failed"), e_const("E_WARNING")])),
                        ],
                        vec![],
                        Some(vec![
                        s_expr(e_call("elephc_web_session_set_gc_probability", vec![e_cast(CastType::Int, e_var("__elephc_opt_gcprob"))])),
                    ]),
                    ),
                ],
                vec![],
                None,
            ),
            s_if(
                e_binop(e_var("__elephc_opt_gcdiv"), BinOp::StrictNotEq, e_null()),
                vec![
                    s_if(
                        e_binop(e_binop(e_call("__elephc_php_version_id", vec![]), BinOp::GtEq, e_int(80400)), BinOp::And, e_binop(e_cast(CastType::Int, e_var("__elephc_opt_gcdiv")), BinOp::LtEq, e_int(0))),
                        vec![
                            s_expr(e_call("__elephc_web_trigger_error", vec![e_str("session_start(): session.gc_divisor must be greater than 0"), e_const("E_WARNING")])),
                            s_expr(e_call("__elephc_web_trigger_error", vec![e_str("session_start(): Setting option \"gc_divisor\" failed"), e_const("E_WARNING")])),
                        ],
                        vec![],
                        Some(vec![
                        s_expr(e_call("elephc_web_session_set_gc_divisor", vec![e_cast(CastType::Int, e_var("__elephc_opt_gcdiv"))])),
                    ]),
                    ),
                ],
                vec![],
                None,
            ),
            s_if(
                e_binop(e_var("__elephc_opt_gcmax"), BinOp::StrictNotEq, e_null()),
                vec![
                    s_expr(e_call("elephc_web_session_set_gc_maxlifetime", vec![e_cast(CastType::Int, e_var("__elephc_opt_gcmax"))])),
                ],
                vec![],
                None,
            ),
            s_if(
                e_binop(e_var("__elephc_opt_sidlen"), BinOp::StrictNotEq, e_null()),
                vec![
                    s_if(
                        e_binop(e_binop(e_call("__elephc_php_version_id", vec![]), BinOp::GtEq, e_int(80400)), BinOp::And, e_binop(e_cast(CastType::Int, e_var("__elephc_opt_sidlen")), BinOp::StrictNotEq, e_int(32))),
                        vec![
                            s_expr(e_call("__elephc_web_trigger_error", vec![e_str("session_start(): session.sid_length INI setting is deprecated"), e_const("E_DEPRECATED")])),
                        ],
                        vec![],
                        None,
                    ),
                    s_if(
                        e_binop(e_call("elephc_web_session_set_sid_length", vec![e_cast(CastType::Int, e_var("__elephc_opt_sidlen"))]), BinOp::StrictNotEq, e_int(1)),
                        vec![
                            s_expr(e_call("__elephc_web_trigger_error", vec![e_str("session_start(): Setting option \"sid_length\" failed"), e_const("E_WARNING")])),
                        ],
                        vec![],
                        None,
                    ),
                ],
                vec![],
                None,
            ),
            s_if(
                e_binop(e_var("__elephc_opt_sidbits"), BinOp::StrictNotEq, e_null()),
                vec![
                    s_if(
                        e_binop(e_binop(e_call("__elephc_php_version_id", vec![]), BinOp::GtEq, e_int(80400)), BinOp::And, e_binop(e_cast(CastType::Int, e_var("__elephc_opt_sidbits")), BinOp::StrictNotEq, e_int(4))),
                        vec![
                            s_expr(e_call("__elephc_web_trigger_error", vec![e_str("session_start(): session.sid_bits_per_character INI setting is deprecated"), e_const("E_DEPRECATED")])),
                        ],
                        vec![],
                        None,
                    ),
                    s_if(
                        e_binop(e_call("elephc_web_session_set_sid_bits_per_character", vec![e_cast(CastType::Int, e_var("__elephc_opt_sidbits"))]), BinOp::StrictNotEq, e_int(1)),
                        vec![
                            s_expr(e_call("__elephc_web_trigger_error", vec![e_str("session_start(): Setting option \"sid_bits_per_character\" failed"), e_const("E_WARNING")])),
                        ],
                        vec![],
                        None,
                    ),
                ],
                vec![],
                None,
            ),
            s_if(
                e_binop(e_var("__elephc_opt_referer"), BinOp::StrictNotEq, e_null()),
                vec![
                    s_if(
                        e_binop(e_binop(e_call("__elephc_php_version_id", vec![]), BinOp::GtEq, e_int(80400)), BinOp::And, e_binop(e_cast(CastType::String, e_var("__elephc_opt_referer")), BinOp::StrictNotEq, e_str(""))),
                        vec![
                            s_expr(e_call("__elephc_web_trigger_error", vec![e_str("session_start(): Usage of session.referer_check INI setting is deprecated"), e_const("E_DEPRECATED")])),
                        ],
                        vec![],
                        None,
                    ),
                    s_expr(e_call("elephc_web_session_set_referer_check", vec![e_cast(CastType::String, e_var("__elephc_opt_referer"))])),
                ],
                vec![],
                None,
            ),
            s_if(
                e_binop(e_var("__elephc_opt_usecookies"), BinOp::StrictNotEq, e_null()),
                vec![
                    s_expr(e_call("elephc_web_session_set_use_cookies", vec![e_call("__elephc_session_ini_bool", vec![e_var("__elephc_opt_usecookies")])])),
                ],
                vec![],
                None,
            ),
            s_if(
                e_binop(e_var("__elephc_opt_useonly"), BinOp::StrictNotEq, e_null()),
                vec![
                    s_if(
                        e_binop(e_binop(e_call("__elephc_php_version_id", vec![]), BinOp::GtEq, e_int(80400)), BinOp::And, e_binop(e_call("__elephc_session_ini_bool", vec![e_var("__elephc_opt_useonly")]), BinOp::StrictEq, e_int(0))),
                        vec![
                            s_expr(e_call("__elephc_web_trigger_error", vec![e_str("session_start(): Disabling session.use_only_cookies INI setting is deprecated"), e_const("E_DEPRECATED")])),
                        ],
                        vec![],
                        None,
                    ),
                    s_expr(e_call("elephc_web_session_set_use_only_cookies", vec![e_call("__elephc_session_ini_bool", vec![e_var("__elephc_opt_useonly")])])),
                ],
                vec![],
                None,
            ),
            s_if(
                e_binop(e_var("__elephc_opt_lazy"), BinOp::StrictNotEq, e_null()),
                vec![
                    s_expr(e_call("elephc_web_session_set_lazy_write", vec![e_call("__elephc_session_ini_bool", vec![e_var("__elephc_opt_lazy")])])),
                ],
                vec![],
                None,
            ),
            s_if(
                e_binop(e_var("__elephc_opt_transsid"), BinOp::StrictNotEq, e_null()),
                vec![
                    s_if(
                        e_binop(e_binop(e_call("__elephc_php_version_id", vec![]), BinOp::GtEq, e_int(80400)), BinOp::And, e_binop(e_call("__elephc_session_ini_bool", vec![e_var("__elephc_opt_transsid")]), BinOp::StrictEq, e_int(1))),
                        vec![
                            s_expr(e_call("__elephc_web_trigger_error", vec![e_str("session_start(): Enabling session.use_trans_sid INI setting is deprecated"), e_const("E_DEPRECATED")])),
                        ],
                        vec![],
                        None,
                    ),
                    s_expr(e_call("elephc_web_session_set_use_trans_sid", vec![e_call("__elephc_session_ini_bool", vec![e_var("__elephc_opt_transsid")])])),
                ],
                vec![],
                None,
            ),
            s_if(
                e_binop(e_var("__elephc_opt_transtags"), BinOp::StrictNotEq, e_null()),
                vec![
                    s_if(
                        e_binop(e_binop(e_call("__elephc_php_version_id", vec![]), BinOp::GtEq, e_int(80400)), BinOp::And, e_binop(e_cast(CastType::String, e_var("__elephc_opt_transtags")), BinOp::StrictNotEq, e_str("a=href,area=href,frame=src,form="))),
                        vec![
                            s_expr(e_call("__elephc_web_trigger_error", vec![e_str("session_start(): Usage of session.trans_sid_tags INI setting is deprecated"), e_const("E_DEPRECATED")])),
                        ],
                        vec![],
                        None,
                    ),
                    s_expr(e_call("elephc_web_session_set_trans_sid_tags", vec![e_cast(CastType::String, e_var("__elephc_opt_transtags"))])),
                ],
                vec![],
                None,
            ),
            s_if(
                e_binop(e_var("__elephc_opt_transhosts"), BinOp::StrictNotEq, e_null()),
                vec![
                    s_if(
                        e_binop(e_binop(e_call("__elephc_php_version_id", vec![]), BinOp::GtEq, e_int(80400)), BinOp::And, e_binop(e_cast(CastType::String, e_var("__elephc_opt_transhosts")), BinOp::StrictNotEq, e_str(""))),
                        vec![
                            s_expr(e_call("__elephc_web_trigger_error", vec![e_str("session_start(): Usage of session.trans_sid_hosts INI setting is deprecated"), e_const("E_DEPRECATED")])),
                        ],
                        vec![],
                        None,
                    ),
                    s_expr(e_call("elephc_web_session_set_trans_sid_hosts", vec![e_cast(CastType::String, e_var("__elephc_opt_transhosts"))])),
                ],
                vec![],
                None,
            ),
            s_foreach(
                e_array(vec![
                    e_array(vec![e_str("session.cookie_secure"), e_var("__elephc_opt_cs")]),
                    e_array(vec![e_str("session.cookie_partitioned"), e_var("__elephc_opt_cpart")]),
                    e_array(vec![e_str("session.cookie_httponly"), e_var("__elephc_opt_ch")]),
                    e_array(vec![e_str("session.use_strict_mode"), e_var("__elephc_opt_strict")]),
                    e_array(vec![e_str("session.use_cookies"), e_var("__elephc_opt_usecookies")]),
                    e_array(vec![e_str("session.use_only_cookies"), e_var("__elephc_opt_useonly")]),
                    e_array(vec![e_str("session.lazy_write"), e_var("__elephc_opt_lazy")]),
                    e_array(vec![e_str("session.use_trans_sid"), e_var("__elephc_opt_transsid")]),
                ]),
                None,
                "__elephc_pair",
                vec![
                    s_if(
                        e_binop(e_index(e_var("__elephc_pair"), e_int(1)), BinOp::StrictNotEq, e_null()),
                        vec![s_expr(e_call("__elephc_session_remember_bool_text", vec![e_index(e_var("__elephc_pair"), e_int(0)), e_index(e_var("__elephc_pair"), e_int(1))]))],
                        vec![],
                        None,
                    ),
                ],
            ),
            s_return(e_call("__elephc_session_start_core", vec![e_var("read_and_close")])),
        ])
        .build()
}

/// `__elephc_session_start_core` — transcribed from the PHP form.
fn decl_fn_elephc_session_start_core() -> Stmt {
    function("__elephc_session_start_core")
        .param("read_and_close", TypeExpr::Int)
        .returns(TypeExpr::Bool)
        .body(vec![
            s_assign("status", e_call("elephc_web_session_get_status", vec![])),
            s_if(
                e_binop(e_var("status"), BinOp::StrictEq, e_const("PHP_SESSION_ACTIVE")),
                vec![
                    s_expr(e_call("__elephc_web_trigger_error", vec![e_str("session_start(): Ignoring session_start() because a session is already active"), e_const("E_NOTICE")])),
                    s_return(e_bool(true)),
                ],
                vec![],
                None,
            ),
            s_assign("__elephc_h", e_static_prop("__ElephcSessionState", "handler")),
            s_assign("name", e_call("elephc_web_session_get_name", vec![])),
            s_assign("save_path", e_call("elephc_web_session_get_save_path", vec![])),
            s_assign("id", e_call("elephc_web_session_get_id", vec![])),
            s_assign("__elephc_use_cookies", e_call("elephc_web_session_get_use_cookies", vec![])),
            s_assign("__elephc_use_only", e_call("elephc_web_session_get_use_only_cookies", vec![])),
            s_assign("__elephc_supplied_id", e_binop(e_var("id"), BinOp::StrictNotEq, e_str(""))),
            s_assign("__elephc_from_cookie", e_bool(false)),
            s_assign("__elephc_from_global", e_bool(false)),
            s_if(
                e_binop(e_binop(e_var("id"), BinOp::StrictEq, e_str("")), BinOp::And, e_binop(e_var("__elephc_use_cookies"), BinOp::StrictEq, e_int(1))),
                vec![
                    s_if(
                        e_call("isset", vec![e_index(e_var("_COOKIE"), e_var("name"))]),
                        vec![
                            s_assign("id", e_cast(CastType::String, e_index(e_var("_COOKIE"), e_var("name")))),
                            s_assign("__elephc_from_cookie", e_bool(true)),
                            s_assign("__elephc_supplied_id", e_bool(true)),
                        ],
                        vec![],
                        None,
                    ),
                ],
                vec![],
                None,
            ),
            s_if(
                e_binop(e_binop(e_var("id"), BinOp::StrictEq, e_str("")), BinOp::And, e_binop(e_var("__elephc_use_only"), BinOp::StrictEq, e_int(0))),
                vec![
                    s_if(
                        e_call("isset", vec![e_index(e_var("_GET"), e_var("name"))]),
                        vec![
                            s_assign("id", e_cast(CastType::String, e_index(e_var("_GET"), e_var("name")))),
                            s_assign("__elephc_supplied_id", e_bool(true)),
                            s_assign("__elephc_from_global", e_bool(true)),
                        ],
                        vec![
                        (e_call("isset", vec![e_index(e_var("_POST"), e_var("name"))]), vec![
                            s_assign("id", e_cast(CastType::String, e_index(e_var("_POST"), e_var("name")))),
                            s_assign("__elephc_supplied_id", e_bool(true)),
                            s_assign("__elephc_from_global", e_bool(true)),
                        ]),
                    ],
                        None,
                    ),
                ],
                vec![],
                None,
            ),
            s_assign("__elephc_refchk", e_call("elephc_web_session_get_referer_check", vec![])),
            s_if(
                e_binop(e_binop(e_binop(e_var("id"), BinOp::StrictNotEq, e_str("")), BinOp::And, e_binop(e_var("__elephc_use_only"), BinOp::StrictEq, e_int(0))), BinOp::And, e_binop(e_var("__elephc_refchk"), BinOp::StrictNotEq, e_str(""))),
                vec![
                    s_assign("__elephc_referer", e_ternary(e_call("isset", vec![e_index(e_var("_SERVER"), e_str("HTTP_REFERER"))]), e_cast(CastType::String, e_index(e_var("_SERVER"), e_str("HTTP_REFERER"))), e_str(""))),
                    s_if(
                        e_binop(e_call("strpos", vec![e_var("__elephc_referer"), e_var("__elephc_refchk")]), BinOp::StrictEq, e_bool(false)),
                        vec![
                            s_assign("id", e_str("")),
                            s_assign("__elephc_supplied_id", e_bool(false)),
                            s_assign("__elephc_from_cookie", e_bool(false)),
                            s_assign("__elephc_from_global", e_bool(false)),
                        ],
                        vec![],
                        None,
                    ),
                ],
                vec![],
                None,
            ),
            s_if(
                e_binop(e_binop(e_var("id"), BinOp::StrictNotEq, e_str("")), BinOp::And, e_binop(e_binop(e_binop(e_binop(e_binop(e_binop(e_binop(e_binop(e_binop(e_call("strpos", vec![e_var("id"), e_str("\r")]), BinOp::StrictNotEq, e_bool(false)), BinOp::Or, e_binop(e_call("strpos", vec![e_var("id"), e_str("\n")]), BinOp::StrictNotEq, e_bool(false))), BinOp::Or, e_binop(e_call("strpos", vec![e_var("id"), e_str("\t")]), BinOp::StrictNotEq, e_bool(false))), BinOp::Or, e_binop(e_call("strpos", vec![e_var("id"), e_str(" ")]), BinOp::StrictNotEq, e_bool(false))), BinOp::Or, e_binop(e_call("strpos", vec![e_var("id"), e_str("<")]), BinOp::StrictNotEq, e_bool(false))), BinOp::Or, e_binop(e_call("strpos", vec![e_var("id"), e_str(">")]), BinOp::StrictNotEq, e_bool(false))), BinOp::Or, e_binop(e_call("strpos", vec![e_var("id"), e_str("'")]), BinOp::StrictNotEq, e_bool(false))), BinOp::Or, e_binop(e_call("strpos", vec![e_var("id"), e_str("\"")]), BinOp::StrictNotEq, e_bool(false))), BinOp::Or, e_binop(e_call("strpos", vec![e_var("id"), e_str("\\")]), BinOp::StrictNotEq, e_bool(false)))),
                vec![
                    s_assign("id", e_str("")),
                    s_assign("__elephc_supplied_id", e_bool(false)),
                    s_assign("__elephc_from_cookie", e_bool(false)),
                    s_assign("__elephc_from_global", e_bool(false)),
                ],
                vec![],
                None,
            ),
            // PHP 8.5.13: validate the whole ID, including embedded NUL bytes.
            // The bridge receives IDs as C strings, so without this check an ID
            // like "validprefix\0junk" would be truncated and accepted as the
            // valid prefix instead of being rejected.
            s_if(
                e_binop(
                    e_binop(e_var("id"), BinOp::StrictNotEq, e_str("")),
                    BinOp::And,
                    e_binop(e_call("strpos", vec![e_var("id"), e_str("\0")]), BinOp::StrictNotEq, e_bool(false)),
                ),
                vec![
                    s_assign("id", e_str("")),
                    s_assign("__elephc_supplied_id", e_bool(false)),
                    s_assign("__elephc_from_cookie", e_bool(false)),
                    s_assign("__elephc_from_global", e_bool(false)),
                ],
                vec![],
                None,
            ),
            s_expr(e_call("elephc_web_session_set_status", vec![e_const("PHP_SESSION_ACTIVE")])),
            s_if(
                e_binop(e_binop(e_var("__elephc_h"), BinOp::StrictNotEq, e_null()), BinOp::And, e_instance_of(e_var("__elephc_h"), "SessionHandlerInterface")),
                vec![
                    s_if(
                        e_not(e_method_call(e_var("__elephc_h"), "open", vec![e_var("save_path"), e_var("name")])),
                        vec![
                            s_expr(e_call("elephc_web_session_set_status", vec![e_const("PHP_SESSION_NONE")])),
                            s_return(e_bool(false)),
                        ],
                        vec![],
                        None,
                    ),
                ],
                vec![],
                None,
            ),
            s_if(
                e_binop(e_binop(e_var("id"), BinOp::StrictNotEq, e_str("")), BinOp::And, e_binop(e_call("elephc_web_session_get_strict_mode", vec![]), BinOp::StrictEq, e_int(1))),
                vec![
                    s_assign("__elephc_id_ok", e_binop(e_call("elephc_web_session_file_exists", vec![e_var("id"), e_var("save_path")]), BinOp::StrictEq, e_int(1))),
                    s_if(
                        e_binop(e_var("__elephc_h"), BinOp::StrictNotEq, e_null()),
                        vec![
                            s_assign("__elephc_id_ok", e_bool(true)),
                            s_if(
                                e_instance_of(e_var("__elephc_h"), "SessionUpdateTimestampHandlerInterface"),
                                vec![
                                    s_assign("__elephc_id_ok", e_method_call(e_var("__elephc_h"), "validateId", vec![e_var("id")])),
                                ],
                                vec![],
                                None,
                            ),
                        ],
                        vec![],
                        None,
                    ),
                    s_if(
                        e_not(e_var("__elephc_id_ok")),
                        vec![
                            s_assign("id", e_str("")),
                            s_assign("__elephc_supplied_id", e_bool(false)),
                            s_assign("__elephc_from_cookie", e_bool(false)),
                            s_assign("__elephc_from_global", e_bool(false)),
                        ],
                        vec![],
                        None,
                    ),
                ],
                vec![],
                None,
            ),
            s_if(
                e_binop(e_var("id"), BinOp::StrictEq, e_str("")),
                vec![
                    s_assign("__elephc_attempt", e_int(0)),
                    s_do_while(vec![
                        s_assign("id", e_call("elephc_web_session_create_id", vec![e_str("")])),
                        s_assign("__elephc_collision", e_binop(e_call("elephc_web_session_file_exists", vec![e_var("id"), e_var("save_path")]), BinOp::StrictEq, e_int(1))),
                        s_assign("__elephc_attempt", e_binop(e_var("__elephc_attempt"), BinOp::Add, e_int(1))),
                    ], e_binop(e_var("__elephc_collision"), BinOp::And, e_binop(e_var("__elephc_attempt"), BinOp::Lt, e_int(3)))),
                    s_if(
                        e_binop(e_var("__elephc_h"), BinOp::StrictNotEq, e_null()),
                        vec![
                            s_if(
                                e_instance_of(e_var("__elephc_h"), "SessionIdInterface"),
                                vec![
                                    s_assign("id", e_method_call(e_var("__elephc_h"), "create_sid", vec![])),
                                ],
                                vec![],
                                None,
                            ),
                        ],
                        vec![],
                        None,
                    ),
                ],
                vec![],
                None,
            ),
            // Keep narrowing nested: the checker does not carry an `instanceof`
            // refinement across the right-hand side of `&&`.
            s_if(
                e_binop(e_var("id"), BinOp::StrictEq, e_str("")),
                vec![
                    s_if(
                        e_binop(e_var("__elephc_h"), BinOp::StrictNotEq, e_null()),
                        vec![s_if(
                            e_instance_of(e_var("__elephc_h"), "SessionHandlerInterface"),
                            vec![s_expr(e_method_call(e_var("__elephc_h"), "close", vec![]))],
                            vec![],
                            None,
                        )],
                        vec![],
                        None,
                    ),
                    s_expr(e_call("elephc_web_session_set_status", vec![e_const("PHP_SESSION_NONE")])),
                    s_return(e_bool(false)),
                ],
                vec![],
                None,
            ),
            s_static_prop_assign("__ElephcSessionState", "sendCookie", e_binop(e_binop(e_binop(e_var("__elephc_use_cookies"), BinOp::StrictEq, e_int(1)), BinOp::And, e_not(e_var("__elephc_from_cookie"))), BinOp::And, e_not(e_var("__elephc_from_global")))),
            s_expr(e_call("elephc_web_session_set_id", vec![e_cast(CastType::String, e_var("id"))])),
            s_assign("_SESSION", e_array(vec![])),
            s_static_prop_assign("__ElephcSessionState", "snapshot", e_str("")),
            s_static_prop_assign("__ElephcSessionState", "snapshotValid", e_bool(false)),
            s_if(
                e_binop(e_binop(e_var("__elephc_h"), BinOp::StrictNotEq, e_null()), BinOp::And, e_instance_of(e_var("__elephc_h"), "SessionHandlerInterface")),
                vec![
                    s_assign("__elephc_hraw", e_method_call(e_var("__elephc_h"), "read", vec![e_cast(CastType::String, e_var("id"))])),
                    s_if(
                        e_binop(e_var("__elephc_hraw"), BinOp::StrictEq, e_bool(false)),
                        vec![
                            s_expr(e_method_call(e_var("__elephc_h"), "close", vec![])),
                            s_expr(e_call("elephc_web_session_set_status", vec![e_const("PHP_SESSION_NONE")])),
                            s_return(e_bool(false)),
                        ],
                        vec![],
                        None,
                    ),
                    s_static_prop_assign("__ElephcSessionState", "snapshot", e_cast(CastType::String, e_var("__elephc_hraw"))),
                    s_static_prop_assign("__ElephcSessionState", "snapshotValid", e_bool(true)),
                    s_if(
                        e_binop(e_var("__elephc_hraw"), BinOp::StrictNotEq, e_str("")),
                        vec![
                            s_expr(e_call("__elephc_session_decode", vec![e_cast(CastType::String, e_var("__elephc_hraw"))])),
                        ],
                        vec![],
                        None,
                    ),
                    s_if(
                        e_binop(e_var("read_and_close"), BinOp::StrictEq, e_int(1)),
                        vec![
                            s_expr(e_method_call(e_var("__elephc_h"), "close", vec![])),
                        ],
                        vec![],
                        None,
                    ),
                ],
                vec![],
                Some(vec![
                s_assign("__elephc_fraw", e_call("__elephc_session_read_file", vec![e_cast(CastType::String, e_var("id")), e_var("save_path"), e_var("read_and_close")])),
                s_if(
                    e_binop(e_call("elephc_web_session_last_read_ok", vec![]), BinOp::StrictNotEq, e_int(1)),
                    vec![
                        s_expr(e_call("elephc_web_session_set_status", vec![e_const("PHP_SESSION_NONE")])),
                        s_return(e_bool(false)),
                    ],
                    vec![],
                    None,
                ),
                s_if(
                    e_binop(e_var("__elephc_fraw"), BinOp::StrictNotEq, e_str("")),
                    vec![
                        s_expr(e_call("__elephc_session_decode", vec![e_var("__elephc_fraw")])),
                    ],
                    vec![],
                    None,
                ),
            ]),
            ),
            s_if(
                e_binop(e_call("elephc_web_session_should_gc", vec![]), BinOp::StrictEq, e_int(1)),
                vec![
                    s_expr(e_call("session_gc", vec![])),
                ],
                vec![],
                None,
            ),
            s_if(
                e_static_prop("__ElephcSessionState", "sendCookie"),
                vec![
                    s_if(
                        e_not(e_call("__elephc_session_send_cookie", vec![])),
                        vec![
                            s_expr(e_call("session_abort", vec![])),
                            s_return(e_bool(false)),
                        ],
                        vec![],
                        None,
                    ),
                ],
                vec![],
                None,
            ),
            s_if(
                e_not(e_call("__elephc_session_send_cache_headers", vec![])),
                vec![
                    s_expr(e_call("session_abort", vec![])),
                    s_return(e_bool(false)),
                ],
                vec![],
                None,
            ),
            s_if(
                e_binop(e_var("read_and_close"), BinOp::StrictEq, e_int(1)),
                vec![
                    s_expr(e_call("elephc_web_session_set_status", vec![e_const("PHP_SESSION_NONE")])),
                ],
                vec![],
                None,
            ),
            s_return(e_bool(true)),
        ])
        .build()
}

/// `session_write_close` — transcribed from the PHP form.
fn decl_fn_session_write_close() -> Stmt {
    function("session_write_close")
        .returns(TypeExpr::Bool)
        .body(vec![
            s_if(
                e_binop(e_call("elephc_web_session_get_status", vec![]), BinOp::StrictNotEq, e_const("PHP_SESSION_ACTIVE")),
                vec![
                    s_return(e_bool(false)),
                ],
                vec![],
                None,
            ),
            s_assign("id", e_call("elephc_web_session_get_id", vec![])),
            s_assign("save_path", e_call("elephc_web_session_get_save_path", vec![])),
            s_assign("__elephc_h", e_static_prop("__ElephcSessionState", "handler")),
            s_assign("__elephc_encoded", e_call("__elephc_session_encode", vec![])),
            s_if(
                e_binop(e_var("__elephc_encoded"), BinOp::StrictEq, e_bool(false)),
                vec![
                    s_if(
                        e_binop(e_binop(e_var("__elephc_h"), BinOp::StrictNotEq, e_null()), BinOp::And, e_instance_of(e_var("__elephc_h"), "SessionHandlerInterface")),
                        vec![
                            s_expr(e_method_call(e_var("__elephc_h"), "write", vec![e_var("id"), e_str("")])),
                            s_expr(e_method_call(e_var("__elephc_h"), "close", vec![])),
                        ],
                        vec![],
                        Some(vec![
                        s_expr(e_call("__elephc_session_write_file", vec![e_var("id"), e_var("save_path"), e_str("")])),
                    ]),
                    ),
                    s_expr(e_call("elephc_web_session_set_status", vec![e_const("PHP_SESSION_NONE")])),
                    s_return(e_bool(true)),
                ],
                vec![],
                None,
            ),
            s_assign("__elephc_data", e_cast(CastType::String, e_var("__elephc_encoded"))),
            s_if(
                e_binop(e_var("__elephc_h"), BinOp::StrictNotEq, e_null()),
                vec![
                    s_assign("__elephc_ts_done", e_bool(false)),
                    s_if(
                        e_binop(e_binop(e_binop(e_call("elephc_web_session_get_lazy_write", vec![]), BinOp::StrictEq, e_int(1)), BinOp::And, e_static_prop("__ElephcSessionState", "snapshotValid")), BinOp::And, e_binop(e_var("__elephc_data"), BinOp::StrictEq, e_static_prop("__ElephcSessionState", "snapshot"))),
                        vec![
                            s_if(
                                e_instance_of(e_var("__elephc_h"), "SessionUpdateTimestampHandlerInterface"),
                                vec![
                                    s_expr(e_method_call(e_var("__elephc_h"), "updateTimestamp", vec![e_var("id"), e_var("__elephc_data")])),
                                    s_assign("__elephc_ts_done", e_bool(true)),
                                ],
                                vec![],
                                None,
                            ),
                        ],
                        vec![],
                        None,
                    ),
                    s_if(
                        e_not(e_var("__elephc_ts_done")),
                        vec![
                            s_expr(e_method_call(e_var("__elephc_h"), "write", vec![e_var("id"), e_var("__elephc_data")])),
                        ],
                        vec![],
                        None,
                    ),
                    s_expr(e_method_call(e_var("__elephc_h"), "close", vec![])),
                ],
                vec![],
                Some(vec![
                s_if(
                    e_binop(e_binop(e_call("elephc_web_session_get_lazy_write", vec![]), BinOp::StrictEq, e_int(1)), BinOp::And, e_binop(e_var("__elephc_data"), BinOp::StrictEq, e_call("__elephc_session_snapshot_bytes", vec![]))),
                    vec![
                        s_expr(e_call("elephc_web_session_touch", vec![e_var("id"), e_var("save_path")])),
                    ],
                    vec![],
                    Some(vec![
                    s_expr(e_call("__elephc_session_write_file", vec![e_var("id"), e_var("save_path"), e_var("__elephc_data")])),
                ]),
                ),
            ]),
            ),
            s_expr(e_call("elephc_web_session_set_status", vec![e_const("PHP_SESSION_NONE")])),
            s_return(e_bool(true)),
        ])
        .build()
}

/// `session_destroy` — transcribed from the PHP form.
fn decl_fn_session_destroy() -> Stmt {
    function("session_destroy")
        .returns(TypeExpr::Bool)
        .body(vec![
            s_if(
                e_binop(e_call("elephc_web_session_get_status", vec![]), BinOp::StrictNotEq, e_const("PHP_SESSION_ACTIVE")),
                vec![
                    s_expr(e_call("__elephc_web_trigger_error", vec![e_str("session_destroy(): Trying to destroy uninitialized session"), e_const("E_WARNING")])),
                    s_return(e_bool(false)),
                ],
                vec![],
                None,
            ),
            s_assign("id", e_call("elephc_web_session_get_id", vec![])),
            s_assign("save_path", e_call("elephc_web_session_get_save_path", vec![])),
            s_assign("__elephc_h", e_static_prop("__ElephcSessionState", "handler")),
            s_assign("__elephc_destroyed", e_bool(true)),
            s_if(
                e_binop(e_binop(e_var("__elephc_h"), BinOp::StrictNotEq, e_null()), BinOp::And, e_instance_of(e_var("__elephc_h"), "SessionHandlerInterface")),
                vec![
                    s_assign("__elephc_destroyed", e_method_call(e_var("__elephc_h"), "destroy", vec![e_var("id")])),
                    s_expr(e_method_call(e_var("__elephc_h"), "close", vec![])),
                ],
                vec![],
                Some(vec![
                s_assign("__elephc_destroyed", e_binop(e_call("elephc_web_session_destroy", vec![e_var("id"), e_var("save_path")]), BinOp::StrictEq, e_int(1))),
            ]),
            ),
            s_expr(e_call("elephc_web_session_set_status", vec![e_const("PHP_SESSION_NONE")])),
            s_expr(e_call("elephc_web_session_set_id", vec![e_str("")])),
            s_return(e_var("__elephc_destroyed")),
        ])
        .build()
}

/// `session_id` — transcribed from the PHP form.
fn decl_fn_session_id() -> Stmt {
    function("session_id")
        .param_default("id", t_nullable(TypeExpr::Str), e_null())
        .returns(t_union(vec![TypeExpr::Str, TypeExpr::False]))
        .body(flatten_groups(vec![
            s_if(
                e_binop(e_binop(e_var("id"), BinOp::StrictNotEq, e_null()), BinOp::And, e_binop(e_call("elephc_web_session_get_status", vec![]), BinOp::StrictEq, e_const("PHP_SESSION_ACTIVE"))),
                vec![
                    s_expr(e_call("__elephc_web_trigger_error", vec![e_str("session_id(): Session ID cannot be changed when a session is active"), e_const("E_WARNING")])),
                    s_return(e_bool(false)),
                ],
                vec![],
                None,
            ),
            late_header_guard_file(),
            late_header_guard_line(),
            late_header_guard("session_id", "Session ID", "id"),
            s_assign("old", e_call("elephc_web_session_get_id", vec![])),
            s_if(
                e_binop(e_var("id"), BinOp::StrictNotEq, e_null()),
                vec![
                    // PHP 8.5.13 validates the whole ID. The bridge stores IDs as
                    // C strings, so an embedded NUL would otherwise become a
                    // truncated but "valid" prefix; clear the ID instead so the
                    // next session_start() generates a fresh one.
                    s_if(
                        e_binop(e_call("strpos", vec![e_cast(CastType::String, e_var("id")), e_str("\0")]), BinOp::StrictNotEq, e_bool(false)),
                        vec![
                            s_expr(e_call("elephc_web_session_clear_id", vec![])),
                        ],
                        vec![],
                        Some(vec![
                            s_expr(e_call("elephc_web_session_set_id", vec![e_cast(CastType::String, e_var("id"))])),
                        ]),
                    ),
                ],
                vec![],
                None,
            ),
            s_return(e_var("old")),
        ]))
        .build()
}

/// Builds the PHP 8.5.13 upload-progress rejection for a session setter.
///
/// Marks one session ini entry as modified in this request.
fn session_ini_mark_modified(option: Expr) -> Stmt {
    s_static_prop_array_assign(
        "__ElephcSessionState",
        "modifiedIni",
        option,
        e_bool(true),
    )
}

/// Emits the upload-progress `Error` guard for a session setting change.
///
/// php-src runs `SESSION_CHECK_UPLOAD_PROGRESS_STATE` inside every session INI
/// modify handler: after the caller's own active-session/header checks and before
/// the value is applied. `changed` is true when this call supplies a new value.
fn session_upload_progress_guard(changed: Expr) -> Stmt {
    s_if(
        e_binop(
            changed,
            BinOp::And,
            e_binop(
                e_call("elephc_web_session_get_upload_progress_enabled", vec![]),
                BinOp::StrictEq,
                e_int(1),
            ),
        ),
        vec![s_throw(e_new(
            "Error",
            vec![e_str(
                "Session ini settings cannot be changed at runtime when session.upload_progress.enabled is On",
            )],
        ))],
        vec![],
        None,
    )
}

/// `session_name` — transcribed from the PHP form.
fn decl_fn_session_name() -> Stmt {
    function("session_name")
        .param_default("name", t_nullable(TypeExpr::Str), e_null())
        .returns(t_union(vec![TypeExpr::Str, TypeExpr::False]))
        .body(flatten_groups(vec![
            s_if(
                e_binop(e_binop(e_var("name"), BinOp::StrictNotEq, e_null()), BinOp::And, e_binop(e_call("elephc_web_session_get_status", vec![]), BinOp::StrictEq, e_const("PHP_SESSION_ACTIVE"))),
                vec![
                    s_expr(e_call("__elephc_web_trigger_error", vec![e_str("session_name(): Session name cannot be changed when a session is active"), e_const("E_WARNING")])),
                    s_return(e_bool(false)),
                ],
                vec![],
                None,
            ),
            late_header_guard_file(),
            late_header_guard_line(),
            late_header_guard("session_name", "Session name", "name"),
            s_if(
                e_binop(e_var("name"), BinOp::StrictNotEq, e_null()),
                vec![session_ini_mark_modified(e_str("session.name"))],
                vec![],
                None,
            ),
            session_upload_progress_guard(e_binop(e_var("name"), BinOp::StrictNotEq, e_null())),
            s_assign("old", e_call("elephc_web_session_get_name", vec![])),
            s_if(
                e_binop(e_var("name"), BinOp::StrictNotEq, e_null()),
                vec![
                    s_if(
                        e_not(e_call("__elephc_session_name_valid", vec![e_cast(CastType::String, e_var("name"))])),
                        vec![
                            s_expr(e_call("__elephc_web_trigger_error", vec![e_binop(e_binop(e_str("session_name(): session.name \""), BinOp::Concat, e_cast(CastType::String, e_var("name"))), BinOp::Concat, e_str("\" must not be numeric, empty, contain null bytes or any of the following characters \"=,;.[ \\t\\r\\n\\013\\014\"")), e_const("E_WARNING")])),
                            s_return(e_var("old")),
                        ],
                        vec![],
                        None,
                    ),
                    s_expr(e_call("elephc_web_session_set_name", vec![e_cast(CastType::String, e_var("name"))])),
                ],
                vec![],
                None,
            ),
            s_return(e_var("old")),
        ]))
        .build()
}

/// `session_status` — transcribed from the PHP form.
fn decl_fn_session_status() -> Stmt {
    function("session_status")
        .returns(TypeExpr::Int)
        .body(vec![
            s_return(e_call("elephc_web_session_get_status", vec![])),
        ])
        .build()
}

/// `session_unset` — transcribed from the PHP form.
fn decl_fn_session_unset() -> Stmt {
    function("session_unset")
        .returns(TypeExpr::Bool)
        .body(vec![
            s_if(
                e_binop(e_call("elephc_web_session_get_status", vec![]), BinOp::StrictNotEq, e_const("PHP_SESSION_ACTIVE")),
                vec![
                    s_return(e_bool(false)),
                ],
                vec![],
                None,
            ),
            s_assign("_SESSION", e_array(vec![])),
            s_return(e_bool(true)),
        ])
        .build()
}

/// `session_encode` — transcribed from the PHP form.
fn decl_fn_session_encode() -> Stmt {
    function("session_encode")
        .returns(t_union(vec![TypeExpr::Str, TypeExpr::False]))
        .body(vec![
            s_if(
                e_binop(e_call("elephc_web_session_get_status", vec![]), BinOp::StrictNotEq, e_const("PHP_SESSION_ACTIVE")),
                vec![
                    s_return(e_bool(false)),
                ],
                vec![],
                None,
            ),
            s_return(e_call("__elephc_session_encode", vec![])),
        ])
        .build()
}

/// `session_decode` — transcribed from the PHP form.
fn decl_fn_session_decode() -> Stmt {
    function("session_decode")
        .param("data", TypeExpr::Str)
        .returns(TypeExpr::Bool)
        .body(vec![
            s_if(
                e_binop(e_call("elephc_web_session_get_status", vec![]), BinOp::StrictNotEq, e_const("PHP_SESSION_ACTIVE")),
                vec![
                    s_return(e_bool(false)),
                ],
                vec![],
                None,
            ),
            s_expr(e_call("__elephc_session_decode", vec![e_var("data")])),
            s_return(e_bool(true)),
        ])
        .build()
}

/// `session_save_path` — transcribed from the PHP form.
fn decl_fn_session_save_path() -> Stmt {
    function("session_save_path")
        .param_default("path", t_nullable(TypeExpr::Str), e_null())
        .returns(t_union(vec![TypeExpr::Str, TypeExpr::False]))
        .body(flatten_groups(vec![
            s_if(
                e_binop(e_binop(e_var("path"), BinOp::StrictNotEq, e_null()), BinOp::And, e_binop(e_call("elephc_web_session_get_status", vec![]), BinOp::StrictEq, e_const("PHP_SESSION_ACTIVE"))),
                vec![
                    s_expr(e_call("__elephc_web_trigger_error", vec![e_str("session_save_path(): Session save path cannot be changed when a session is active"), e_const("E_WARNING")])),
                    s_return(e_bool(false)),
                ],
                vec![],
                None,
            ),
            late_header_guard_file(),
            late_header_guard_line(),
            late_header_guard("session_save_path", "Session save path", "path"),
            s_if(
                e_binop(e_var("path"), BinOp::StrictNotEq, e_null()),
                vec![session_ini_mark_modified(e_str("session.save_path"))],
                vec![],
                None,
            ),
            session_upload_progress_guard(e_binop(e_var("path"), BinOp::StrictNotEq, e_null())),
            s_assign("old", e_call("elephc_web_session_get_save_path", vec![])),
            s_if(
                e_binop(e_var("path"), BinOp::StrictNotEq, e_null()),
                vec![
                    s_expr(e_call("elephc_web_session_set_save_path", vec![e_cast(CastType::String, e_var("path"))])),
                ],
                vec![],
                None,
            ),
            s_return(e_var("old")),
        ]))
        .build()
}

/// `session_regenerate_id` — transcribed from the PHP form.
fn decl_fn_session_regenerate_id() -> Stmt {
    function("session_regenerate_id")
        .param_default("delete_old", TypeExpr::Bool, e_bool(false))
        .returns(TypeExpr::Bool)
        .body(vec![
            s_if(
                e_binop(e_call("elephc_web_session_get_status", vec![]), BinOp::StrictNotEq, e_const("PHP_SESSION_ACTIVE")),
                vec![
                    s_expr(e_call("__elephc_web_trigger_error", vec![e_str("session_regenerate_id(): Session ID cannot be regenerated when there is no active session"), e_const("E_WARNING")])),
                    s_return(e_bool(false)),
                ],
                vec![],
                None,
            ),
            s_assign("old_id", e_call("elephc_web_session_get_id", vec![])),
            s_assign("save_path", e_call("elephc_web_session_get_save_path", vec![])),
            s_assign("__elephc_h", e_static_prop("__ElephcSessionState", "handler")),
            s_assign("__elephc_encoded", e_call("__elephc_session_encode", vec![])),
            s_if(
                e_binop(e_var("__elephc_encoded"), BinOp::StrictEq, e_bool(false)),
                vec![
                    s_return(e_bool(false)),
                ],
                vec![],
                None,
            ),
            s_assign("__elephc_current", e_cast(CastType::String, e_var("__elephc_encoded"))),
            s_if(
                e_var("delete_old"),
                vec![
                    s_if(
                        e_binop(e_binop(e_var("__elephc_h"), BinOp::StrictNotEq, e_null()), BinOp::And, e_instance_of(e_var("__elephc_h"), "SessionHandlerInterface")),
                        vec![
                            s_if(
                                e_not(e_method_call(e_var("__elephc_h"), "destroy", vec![e_var("old_id")])),
                                vec![
                                    s_return(e_bool(false)),
                                ],
                                vec![],
                                None,
                            ),
                        ],
                        vec![],
                        Some(vec![
                        s_if(
                            e_binop(e_call("elephc_web_session_destroy", vec![e_var("old_id"), e_var("save_path")]), BinOp::StrictNotEq, e_int(1)),
                            vec![
                                s_return(e_bool(false)),
                            ],
                            vec![],
                            None,
                        ),
                    ]),
                    ),
                ],
                vec![],
                Some(vec![
                s_if(
                    e_binop(e_binop(e_var("__elephc_h"), BinOp::StrictNotEq, e_null()), BinOp::And, e_instance_of(e_var("__elephc_h"), "SessionHandlerInterface")),
                    vec![
                        s_if(
                            e_not(e_method_call(e_var("__elephc_h"), "write", vec![e_var("old_id"), e_var("__elephc_current")])),
                            vec![
                                s_return(e_bool(false)),
                            ],
                            vec![],
                            None,
                        ),
                    ],
                    vec![],
                    Some(vec![
                    s_if(
                        e_binop(e_call("__elephc_session_write_file", vec![e_var("old_id"), e_var("save_path"), e_var("__elephc_current")]), BinOp::StrictNotEq, e_int(1)),
                        vec![
                            s_return(e_bool(false)),
                        ],
                        vec![],
                        None,
                    ),
                ]),
                ),
            ]),
            ),
            s_if(
                e_binop(e_binop(e_var("__elephc_h"), BinOp::StrictNotEq, e_null()), BinOp::And, e_instance_of(e_var("__elephc_h"), "SessionHandlerInterface")),
                vec![
                    s_expr(e_method_call(e_var("__elephc_h"), "close", vec![])),
                ],
                vec![],
                None,
            ),
            s_assign("__elephc_attempt", e_int(0)),
            s_do_while(vec![
                s_assign("new_id", e_call("elephc_web_session_create_id", vec![e_str("")])),
                s_if(
                    e_binop(e_var("__elephc_h"), BinOp::StrictNotEq, e_null()),
                    vec![
                        s_if(
                            e_instance_of(e_var("__elephc_h"), "SessionIdInterface"),
                            vec![
                                s_assign("new_id", e_method_call(e_var("__elephc_h"), "create_sid", vec![])),
                            ],
                            vec![],
                            None,
                        ),
                    ],
                    vec![],
                    None,
                ),
                s_assign("__elephc_collision", e_binop(e_call("elephc_web_session_file_exists", vec![e_var("new_id"), e_var("save_path")]), BinOp::StrictEq, e_int(1))),
                s_if(
                    e_binop(e_var("__elephc_h"), BinOp::StrictNotEq, e_null()),
                    vec![
                        s_if(
                            e_instance_of(e_var("__elephc_h"), "SessionUpdateTimestampHandlerInterface"),
                            vec![
                                s_assign("__elephc_collision", e_method_call(e_var("__elephc_h"), "validateId", vec![e_var("new_id")])),
                            ],
                            vec![],
                            None,
                        ),
                    ],
                    vec![],
                    None,
                ),
                s_assign("__elephc_attempt", e_binop(e_var("__elephc_attempt"), BinOp::Add, e_int(1))),
            ], e_binop(e_var("__elephc_collision"), BinOp::And, e_binop(e_var("__elephc_attempt"), BinOp::Lt, e_int(3)))),
            s_if(
                e_binop(e_binop(e_var("new_id"), BinOp::StrictEq, e_str("")), BinOp::Or, e_var("__elephc_collision")),
                vec![
                    s_return(e_bool(false)),
                ],
                vec![],
                None,
            ),
            s_expr(e_call("elephc_web_session_set_id", vec![e_var("new_id")])),
            s_if(
                e_binop(e_binop(e_var("__elephc_h"), BinOp::StrictNotEq, e_null()), BinOp::And, e_instance_of(e_var("__elephc_h"), "SessionHandlerInterface")),
                vec![
                    s_if(
                        e_not(e_method_call(e_var("__elephc_h"), "open", vec![e_var("save_path"), e_call("elephc_web_session_get_name", vec![])])),
                        vec![
                            s_return(e_bool(false)),
                        ],
                        vec![],
                        None,
                    ),
                    s_if(
                        e_binop(e_method_call(e_var("__elephc_h"), "read", vec![e_var("new_id")]), BinOp::StrictEq, e_bool(false)),
                        vec![
                            s_expr(e_method_call(e_var("__elephc_h"), "close", vec![])),
                            s_return(e_bool(false)),
                        ],
                        vec![],
                        None,
                    ),
                    s_static_prop_assign("__ElephcSessionState", "snapshot", e_str("")),
                    s_static_prop_assign("__ElephcSessionState", "snapshotValid", e_bool(false)),
                ],
                vec![],
                Some(vec![
                s_expr(e_call("__elephc_session_read_file", vec![e_var("new_id"), e_var("save_path"), e_int(0)])),
            ]),
            ),
            s_if(
                e_binop(e_call("elephc_web_session_get_use_cookies", vec![]), BinOp::StrictEq, e_int(1)),
                vec![
                    s_if(
                        e_not(e_call("__elephc_session_send_cookie", vec![e_str("session_regenerate_id")])),
                        vec![
                            s_return(e_bool(false)),
                        ],
                        vec![],
                        None,
                    ),
                ],
                vec![],
                None,
            ),
            s_return(e_bool(true)),
        ])
        .build()
}

/// `session_create_id` — transcribed from the PHP form.
fn decl_fn_session_create_id() -> Stmt {
    function("session_create_id")
        .param_default("prefix", TypeExpr::Str, e_str(""))
        .returns(t_union(vec![TypeExpr::Str, TypeExpr::False]))
        .body(vec![
            s_if(
                e_binop(e_call("strpos", vec![e_var("prefix"), e_str("\0")]), BinOp::StrictNotEq, e_bool(false)),
                vec![
                    s_throw(e_new("ValueError", vec![e_str("session_create_id(): Argument #1 ($prefix) must not contain any null bytes")])),
                ],
                vec![],
                None,
            ),
            s_if(
                e_binop(e_binop(e_call("__elephc_php_version_id", vec![]), BinOp::GtEq, e_int(80400)), BinOp::And, e_binop(e_call("strlen", vec![e_var("prefix")]), BinOp::Gt, e_int(256))),
                vec![
                    s_throw(e_new("ValueError", vec![e_str("session_create_id(): Argument #1 ($prefix) cannot be longer than 256 characters")])),
                ],
                vec![],
                None,
            ),
            s_assign("__elephc_created_id", e_call("elephc_web_session_create_id", vec![e_var("prefix")])),
            // An empty result is entropy failure whatever the prefix was, so the `false` return sits
            // OUTSIDE the prefix test: nesting it under `$prefix !== ''` let an empty generated id
            // escape as a string for the default empty prefix.
            s_if(
                e_binop(e_var("__elephc_created_id"), BinOp::StrictEq, e_str("")),
                vec![
                    s_if(
                        e_binop(e_var("prefix"), BinOp::StrictNotEq, e_str("")),
                        vec![s_expr(e_call("__elephc_web_trigger_error", vec![e_str("session_create_id(): Prefix cannot contain special characters. Only the A-Z, a-z, 0-9, \"-\", and \",\" characters are allowed"), e_const("E_WARNING")]))],
                        vec![],
                        None,
                    ),
                    s_return(e_bool(false)),
                ],
                vec![],
                None,
            ),
            s_return(e_var("__elephc_created_id")),
        ])
        .build()
}

/// `session_gc` — transcribed from the PHP form.
fn decl_fn_session_gc() -> Stmt {
    function("session_gc")
        .returns(t_union(vec![TypeExpr::Int, TypeExpr::False]))
        .body(vec![
            s_if(
                e_binop(e_call("elephc_web_session_get_status", vec![]), BinOp::StrictNotEq, e_const("PHP_SESSION_ACTIVE")),
                vec![
                    s_expr(e_call("__elephc_web_trigger_error", vec![e_str("session_gc(): Session cannot be garbage collected when there is no active session"), e_const("E_WARNING")])),
                    s_return(e_bool(false)),
                ],
                vec![],
                None,
            ),
            s_assign("__elephc_h", e_static_prop("__ElephcSessionState", "handler")),
            s_assign("maxlifetime", e_call("elephc_web_session_get_gc_maxlifetime", vec![])),
            s_if(
                e_binop(e_binop(e_var("__elephc_h"), BinOp::StrictNotEq, e_null()), BinOp::And, e_instance_of(e_var("__elephc_h"), "SessionHandlerInterface")),
                vec![
                    s_return(e_method_call(e_var("__elephc_h"), "gc", vec![e_var("maxlifetime")])),
                ],
                vec![],
                None,
            ),
            s_assign("save_path", e_call("elephc_web_session_get_save_path", vec![])),
            s_return(e_call("elephc_web_session_gc", vec![e_var("save_path"), e_var("maxlifetime")])),
        ])
        .build()
}

/// `session_abort` — transcribed from the PHP form.
fn decl_fn_session_abort() -> Stmt {
    function("session_abort")
        .returns(TypeExpr::Bool)
        .body(vec![
            s_if(
                e_binop(e_call("elephc_web_session_get_status", vec![]), BinOp::StrictNotEq, e_const("PHP_SESSION_ACTIVE")),
                vec![
                    s_return(e_bool(false)),
                ],
                vec![],
                None,
            ),
            s_assign("id", e_call("elephc_web_session_get_id", vec![])),
            s_assign("save_path", e_call("elephc_web_session_get_save_path", vec![])),
            s_assign("__elephc_h", e_static_prop("__ElephcSessionState", "handler")),
            s_if(
                e_binop(e_binop(e_var("__elephc_h"), BinOp::StrictNotEq, e_null()), BinOp::And, e_instance_of(e_var("__elephc_h"), "SessionHandlerInterface")),
                vec![
                    s_expr(e_method_call(e_var("__elephc_h"), "close", vec![])),
                ],
                vec![],
                Some(vec![
                s_expr(e_call("elephc_web_session_abort", vec![e_var("id"), e_var("save_path")])),
            ]),
            ),
            s_expr(e_call("elephc_web_session_set_status", vec![e_const("PHP_SESSION_NONE")])),
            s_return(e_bool(true)),
        ])
        .build()
}

/// `session_reset` — transcribed from the PHP form.
fn decl_fn_session_reset() -> Stmt {
    function("session_reset")
        .returns(TypeExpr::Bool)
        .body(vec![
            s_if(
                e_binop(e_call("elephc_web_session_get_status", vec![]), BinOp::StrictNotEq, e_const("PHP_SESSION_ACTIVE")),
                vec![
                    s_return(e_bool(false)),
                ],
                vec![],
                None,
            ),
            s_assign("__elephc_h", e_static_prop("__ElephcSessionState", "handler")),
            s_assign("_SESSION", e_array(vec![])),
            s_if(
                e_instance_of(e_var("__elephc_h"), "SessionHandlerInterface"),
                vec![
                    s_assign("id", e_call("elephc_web_session_get_id", vec![])),
                    s_assign("raw", e_cast(CastType::String, e_method_call(e_var("__elephc_h"), "read", vec![e_var("id")]))),
                    s_if(
                        e_binop(e_var("raw"), BinOp::StrictNotEq, e_str("")),
                        vec![
                            s_expr(e_call("__elephc_session_decode", vec![e_var("raw")])),
                        ],
                        vec![],
                        None,
                    ),
                ],
                vec![],
                Some(vec![
                s_assign("raw", e_call("__elephc_session_snapshot_bytes", vec![])),
                s_if(
                    e_binop(e_var("raw"), BinOp::StrictNotEq, e_str("")),
                    vec![
                        s_expr(e_call("__elephc_session_decode", vec![e_var("raw")])),
                    ],
                    vec![],
                    None,
                ),
            ]),
            ),
            s_return(e_bool(true)),
        ])
        .build()
}

/// `session_cache_limiter` — transcribed from the PHP form.
fn decl_fn_session_cache_limiter() -> Stmt {
    function("session_cache_limiter")
        .param_default("value", t_nullable(TypeExpr::Str), e_null())
        .returns(t_union(vec![TypeExpr::Str, TypeExpr::False]))
        .body(flatten_groups(vec![
            s_if(
                e_binop(e_binop(e_var("value"), BinOp::StrictNotEq, e_null()), BinOp::And, e_binop(e_call("elephc_web_session_get_status", vec![]), BinOp::StrictEq, e_const("PHP_SESSION_ACTIVE"))),
                vec![
                    s_return(e_bool(false)),
                ],
                vec![],
                None,
            ),
            late_header_guard_file(),
            late_header_guard_line(),
            late_header_guard("session_cache_limiter", "Session cache limiter", "value"),
            s_if(
                e_binop(e_var("value"), BinOp::StrictNotEq, e_null()),
                vec![session_ini_mark_modified(e_str("session.cache_limiter"))],
                vec![],
                None,
            ),
            session_upload_progress_guard(e_binop(e_var("value"), BinOp::StrictNotEq, e_null())),
            s_assign("old", e_call("elephc_web_session_get_cache_limiter", vec![])),
            s_if(
                e_binop(e_var("value"), BinOp::StrictNotEq, e_null()),
                vec![
                    s_expr(e_call("elephc_web_session_set_cache_limiter", vec![e_cast(CastType::String, e_var("value"))])),
                ],
                vec![],
                None,
            ),
            s_return(e_var("old")),
        ]))
        .build()
}

/// `session_cache_expire` — transcribed from the PHP form.
fn decl_fn_session_cache_expire() -> Stmt {
    function("session_cache_expire")
        .param_default("value", t_nullable(TypeExpr::Int), e_null())
        .returns(t_union(vec![TypeExpr::Int, TypeExpr::False]))
        .body(flatten_groups(vec![
            s_if(
                e_binop(e_binop(e_var("value"), BinOp::StrictNotEq, e_null()), BinOp::And, e_binop(e_call("elephc_web_session_get_status", vec![]), BinOp::StrictEq, e_const("PHP_SESSION_ACTIVE"))),
                vec![
                    s_return(e_bool(false)),
                ],
                vec![],
                None,
            ),
            late_header_guard_file(),
            late_header_guard_line(),
            late_header_guard("session_cache_expire", "Session cache expiration", "value"),
            s_if(
                e_binop(e_var("value"), BinOp::StrictNotEq, e_null()),
                vec![session_ini_mark_modified(e_str("session.cache_expire"))],
                vec![],
                None,
            ),
            session_upload_progress_guard(e_binop(e_var("value"), BinOp::StrictNotEq, e_null())),
            s_assign("old", e_call("elephc_web_session_get_cache_expire", vec![])),
            s_if(
                e_binop(e_var("value"), BinOp::StrictNotEq, e_null()),
                vec![
                    s_expr(e_call("elephc_web_session_set_cache_expire", vec![e_cast(CastType::Int, e_var("value"))])),
                ],
                vec![],
                None,
            ),
            s_return(e_var("old")),
        ]))
        .build()
}

/// `session_get_cookie_params` — transcribed from the PHP form.
fn decl_fn_session_get_cookie_params() -> Stmt {
    function("session_get_cookie_params")
        .returns(t_array())
        .body(vec![
            s_assign("__elephc_cookie_params", e_array_assoc(vec![(e_str("lifetime"), e_call("elephc_web_session_get_cookie_lifetime", vec![])), (e_str("path"), e_call("elephc_web_session_get_cookie_path", vec![])), (e_str("domain"), e_call("elephc_web_session_get_cookie_domain", vec![])), (e_str("secure"), e_cast(CastType::Bool, e_call("elephc_web_session_get_cookie_secure", vec![]))), (e_str("httponly"), e_cast(CastType::Bool, e_call("elephc_web_session_get_cookie_httponly", vec![]))), (e_str("samesite"), e_call("elephc_web_session_get_cookie_samesite", vec![]))])),
            s_if(
                e_binop(e_call("__elephc_php_version_id", vec![]), BinOp::GtEq, e_int(80500)),
                vec![
                    s_assign("__elephc_cookie_params", e_array_assoc(vec![(e_str("lifetime"), e_call("elephc_web_session_get_cookie_lifetime", vec![])), (e_str("path"), e_call("elephc_web_session_get_cookie_path", vec![])), (e_str("domain"), e_call("elephc_web_session_get_cookie_domain", vec![])), (e_str("secure"), e_cast(CastType::Bool, e_call("elephc_web_session_get_cookie_secure", vec![]))), (e_str("partitioned"), e_cast(CastType::Bool, e_call("elephc_web_session_get_cookie_partitioned", vec![]))), (e_str("httponly"), e_cast(CastType::Bool, e_call("elephc_web_session_get_cookie_httponly", vec![]))), (e_str("samesite"), e_call("elephc_web_session_get_cookie_samesite", vec![]))])),
                ],
                vec![],
                None,
            ),
            s_return(e_var("__elephc_cookie_params")),
        ])
        .build()
}

/// `session_set_cookie_params` — transcribed from the PHP form.
fn decl_fn_session_set_cookie_params() -> Stmt {
    function("session_set_cookie_params")
        .variadic("args", Some(t_mixed()))
        .returns(TypeExpr::Bool)
        .body(vec![
            s_if(
                e_binop(e_call("elephc_web_session_get_use_cookies", vec![]), BinOp::StrictEq, e_int(0)),
                vec![
                    s_expr(e_call("__elephc_web_trigger_error", vec![e_str("session_set_cookie_params(): Session cookies cannot be used when session.use_cookies is disabled"), e_const("E_WARNING")])),
                    s_return(e_bool(false)),
                ],
                vec![],
                None,
            ),
            s_if(
                e_binop(e_call("elephc_web_session_get_status", vec![]), BinOp::StrictEq, e_const("PHP_SESSION_ACTIVE")),
                vec![
                    s_expr(e_call("__elephc_web_trigger_error", vec![e_str("session_set_cookie_params(): Session cookie parameters cannot be changed when a session is active"), e_const("E_WARNING")])),
                    s_return(e_bool(false)),
                ],
                vec![],
                None,
            ),
            s_assign("__elephc_scp_cl", e_call("elephc_web_session_get_cookie_lifetime", vec![])),
            s_assign("__elephc_scp_cp", e_call("elephc_web_session_get_cookie_path", vec![])),
            s_assign("__elephc_scp_cd", e_call("elephc_web_session_get_cookie_domain", vec![])),
            s_assign("__elephc_scp_cs", e_call("elephc_web_session_get_cookie_secure", vec![])),
            s_assign("__elephc_scp_cpart", e_call("elephc_web_session_get_cookie_partitioned", vec![])),
            s_assign("__elephc_scp_ch", e_call("elephc_web_session_get_cookie_httponly", vec![])),
            s_assign("__elephc_scp_css", e_call("elephc_web_session_get_cookie_samesite", vec![])),
            s_if(
                e_binop(e_binop(e_call("count", vec![e_var("args")]), BinOp::StrictEq, e_int(1)), BinOp::And, e_call("is_array", vec![e_index(e_var("args"), e_int(0))])),
                vec![
                    s_array_assign("_ENV", e_str("_elephc_scp"), e_index(e_var("args"), e_int(0))),
                    s_assign("__elephc_scp_found", e_int(0)),
                    s_foreach(e_index(e_var("_ENV"), e_str("_elephc_scp")), Some("__elephc_scp_key"), "__elephc_scp_value", vec![
                        s_if(
                            e_call("is_int", vec![e_var("__elephc_scp_key")]),
                            vec![
                                s_expr(e_call("__elephc_web_trigger_error", vec![e_str("session_set_cookie_params(): Argument #1 ($lifetime_or_options) cannot contain numeric keys"), e_const("E_WARNING")])),
                                s_continue(1),
                            ],
                            vec![],
                            None,
                        ),
                        s_assign("__elephc_scp_normalized", e_call("strtolower", vec![e_cast(CastType::String, e_var("__elephc_scp_key"))])),
                        s_if(
                            e_binop(e_var("__elephc_scp_normalized"), BinOp::StrictEq, e_str("lifetime")),
                            vec![
                                s_assign("__elephc_scp_cl", e_cast(CastType::Int, e_var("__elephc_scp_value"))),
                                s_expr(e_post_inc("__elephc_scp_found")),
                            ],
                            vec![
                            (e_binop(e_var("__elephc_scp_normalized"), BinOp::StrictEq, e_str("path")), vec![
                                s_assign("__elephc_scp_cp", e_cast(CastType::String, e_var("__elephc_scp_value"))),
                                s_expr(e_post_inc("__elephc_scp_found")),
                            ]),
                            (e_binop(e_var("__elephc_scp_normalized"), BinOp::StrictEq, e_str("domain")), vec![
                                s_assign("__elephc_scp_cd", e_cast(CastType::String, e_var("__elephc_scp_value"))),
                                s_expr(e_post_inc("__elephc_scp_found")),
                            ]),
                            (e_binop(e_var("__elephc_scp_normalized"), BinOp::StrictEq, e_str("secure")), vec![
                                s_assign("__elephc_scp_cs", e_ternary(e_var("__elephc_scp_value"), e_int(1), e_int(0))),
                                s_expr(e_post_inc("__elephc_scp_found")),
                            ]),
                            (e_binop(e_binop(e_var("__elephc_scp_normalized"), BinOp::StrictEq, e_str("partitioned")), BinOp::And, e_binop(e_call("__elephc_php_version_id", vec![]), BinOp::GtEq, e_int(80500))), vec![
                                s_assign("__elephc_scp_cpart", e_ternary(e_var("__elephc_scp_value"), e_int(1), e_int(0))),
                                s_expr(e_post_inc("__elephc_scp_found")),
                            ]),
                            (e_binop(e_var("__elephc_scp_normalized"), BinOp::StrictEq, e_str("httponly")), vec![
                                s_assign("__elephc_scp_ch", e_ternary(e_var("__elephc_scp_value"), e_int(1), e_int(0))),
                                s_expr(e_post_inc("__elephc_scp_found")),
                            ]),
                            (e_binop(e_var("__elephc_scp_normalized"), BinOp::StrictEq, e_str("samesite")), vec![
                                s_assign("__elephc_scp_css", e_cast(CastType::String, e_var("__elephc_scp_value"))),
                                s_expr(e_post_inc("__elephc_scp_found")),
                            ]),
                        ],
                            Some(vec![
                            s_expr(e_call("__elephc_web_trigger_error", vec![e_binop(e_binop(e_str("session_set_cookie_params(): Argument #1 ($lifetime_or_options) contains an unrecognized key \""), BinOp::Concat, e_cast(CastType::String, e_var("__elephc_scp_key"))), BinOp::Concat, e_str("\"")), e_const("E_WARNING")])),
                        ]),
                        ),
                    ]),
                    s_expr(e_call("unset", vec![e_index(e_var("_ENV"), e_str("_elephc_scp"))])),
                    s_if(
                        e_binop(e_var("__elephc_scp_found"), BinOp::StrictEq, e_int(0)),
                        vec![
                            s_throw(e_new("ValueError", vec![e_str("session_set_cookie_params(): Argument #1 ($lifetime_or_options) must contain at least 1 valid key")])),
                        ],
                        vec![],
                        None,
                    ),
                ],
                vec![],
                Some(vec![
                s_if(
                    e_binop(e_call("count", vec![e_var("args")]), BinOp::Gt, e_int(0)),
                    vec![
                        s_assign("__elephc_scp_cl", e_cast(CastType::Int, e_index(e_var("args"), e_int(0)))),
                    ],
                    vec![],
                    None,
                ),
                s_if(
                    e_binop(e_call("count", vec![e_var("args")]), BinOp::Gt, e_int(1)),
                    vec![
                        s_assign("__elephc_scp_cp", e_cast(CastType::String, e_index(e_var("args"), e_int(1)))),
                    ],
                    vec![],
                    None,
                ),
                s_if(
                    e_binop(e_call("count", vec![e_var("args")]), BinOp::Gt, e_int(2)),
                    vec![
                        s_assign("__elephc_scp_cd", e_cast(CastType::String, e_index(e_var("args"), e_int(2)))),
                    ],
                    vec![],
                    None,
                ),
                s_if(
                    e_binop(e_call("count", vec![e_var("args")]), BinOp::Gt, e_int(3)),
                    vec![
                        s_assign("__elephc_scp_cs", e_cast(CastType::Int, e_index(e_var("args"), e_int(3)))),
                    ],
                    vec![],
                    None,
                ),
                s_if(
                    e_binop(e_call("count", vec![e_var("args")]), BinOp::Gt, e_int(4)),
                    vec![
                        s_assign("__elephc_scp_ch", e_cast(CastType::Int, e_index(e_var("args"), e_int(4)))),
                    ],
                    vec![],
                    None,
                ),
            ]),
            ),
            s_if(
                e_binop(e_var("__elephc_scp_cl"), BinOp::Lt, e_int(0)),
                vec![
                    s_return(e_bool(false)),
                ],
                vec![],
                None,
            ),
            s_if(
                e_binop(e_binop(e_binop(e_binop(e_var("__elephc_scp_css"), BinOp::StrictNotEq, e_str("")), BinOp::And, e_binop(e_call("strtolower", vec![e_cast(CastType::String, e_var("__elephc_scp_css"))]), BinOp::StrictNotEq, e_str("strict"))), BinOp::And, e_binop(e_call("strtolower", vec![e_cast(CastType::String, e_var("__elephc_scp_css"))]), BinOp::StrictNotEq, e_str("lax"))), BinOp::And, e_binop(e_call("strtolower", vec![e_cast(CastType::String, e_var("__elephc_scp_css"))]), BinOp::StrictNotEq, e_str("none"))),
                vec![
                    s_return(e_bool(false)),
                ],
                vec![],
                None,
            ),
            session_ini_mark_modified(e_str("session.cookie_lifetime")),
            session_ini_mark_modified(e_str("session.cookie_path")),
            session_ini_mark_modified(e_str("session.cookie_domain")),
            session_ini_mark_modified(e_str("session.cookie_secure")),
            session_ini_mark_modified(e_str("session.cookie_partitioned")),
            session_ini_mark_modified(e_str("session.cookie_httponly")),
            session_ini_mark_modified(e_str("session.cookie_samesite")),
            session_upload_progress_guard(e_bool(true)),
            s_expr(e_call("elephc_web_session_set_cookie_params", vec![e_var("__elephc_scp_cl"), e_var("__elephc_scp_cp"), e_var("__elephc_scp_cd"), e_var("__elephc_scp_cs"), e_var("__elephc_scp_cpart"), e_var("__elephc_scp_ch"), e_var("__elephc_scp_css")])),
            s_return(e_bool(true)),
        ])
        .build()
}

/// `session_commit` — transcribed from the PHP form.
fn decl_fn_session_commit() -> Stmt {
    function("session_commit")
        .returns(TypeExpr::Bool)
        .body(vec![
            s_return(e_call("session_write_close", vec![])),
        ])
        .build()
}

/// `session_register_shutdown` — transcribed from the PHP form.
fn decl_fn_session_register_shutdown() -> Stmt {
    function("session_register_shutdown")
        .returns(TypeExpr::Void)
        .body(vec![
            s_static_prop_assign("__ElephcSessionState", "shutdown", e_bool(true)),
        ])
        .build()
}

/// `session_module_name` — transcribed from the PHP form.
fn decl_fn_session_module_name() -> Stmt {
    function("session_module_name")
        .param_default("module", t_nullable(TypeExpr::Str), e_null())
        .returns(t_union(vec![TypeExpr::Str, TypeExpr::False]))
        .body(vec![
            s_assign("__elephc_old_module", e_ternary(e_binop(e_static_prop("__ElephcSessionState", "handler"), BinOp::StrictNotEq, e_null()), e_str("user"), e_str("files"))),
            s_if(
                e_binop(e_var("module"), BinOp::StrictEq, e_null()),
                vec![
                    s_return(e_var("__elephc_old_module")),
                ],
                vec![],
                None,
            ),
            s_if(
                e_binop(e_call("elephc_web_session_get_status", vec![]), BinOp::StrictEq, e_const("PHP_SESSION_ACTIVE")),
                vec![
                    s_return(e_bool(false)),
                ],
                vec![],
                None,
            ),
            s_if(
                e_binop(e_call("strtolower", vec![e_var("module")]), BinOp::StrictNotEq, e_str("files")),
                vec![
                    s_return(e_bool(false)),
                ],
                vec![],
                None,
            ),
            session_ini_mark_modified(e_str("session.save_handler")),
            session_upload_progress_guard(e_bool(true)),
            s_static_prop_assign("__ElephcSessionState", "handler", e_null()),
            s_return(e_var("__elephc_old_module")),
        ])
        .build()
}

/// `session_set_save_handler` — transcribed from the PHP form.
fn decl_fn_session_set_save_handler() -> Stmt {
    function("session_set_save_handler")
        // php declares `SessionHandlerInterface|callable $open`. Left untyped, the checker
        // specialized it to a call site's `string` (the callback-name form), and the
        // `instanceof SessionHandlerInterface` branch then stored a `string` into the typed
        // `$handler` static: the whole program was refused.
        .param_default("handler_or_open", t_mixed(), e_null())
        .param_untyped_default("register_or_close", e_bool(true))
        .param_untyped_default("read", e_null())
        .param_untyped_default("write", e_null())
        .param_untyped_default("destroy", e_null())
        .param_untyped_default("gc", e_null())
        .param_untyped_default("create_sid", e_null())
        .param_untyped_default("validate_id", e_null())
        .param_untyped_default("update_timestamp", e_null())
        .returns(TypeExpr::Bool)
        .body(vec![
            s_if(
                e_binop(e_call("elephc_web_session_get_status", vec![]), BinOp::StrictEq, e_const("PHP_SESSION_ACTIVE")),
                vec![
                    s_return(e_bool(false)),
                ],
                vec![],
                None,
            ),
            // php-src calls set_user_save_handler_ini() (and therefore the guarded
            // modify handler) only when the current module is not already "user".
            s_if(
                e_binop(
                    e_static_prop("__ElephcSessionState", "handler"),
                    BinOp::StrictEq,
                    e_null(),
                ),
                vec![
                    session_ini_mark_modified(e_str("session.save_handler")),
                    session_upload_progress_guard(e_bool(true)),
                ],
                vec![],
                None,
            ),
            s_if(
                e_instance_of(e_var("handler_or_open"), "SessionHandlerInterface"),
                vec![
                    s_static_prop_assign("__ElephcSessionState", "handler", e_var("handler_or_open")),
                    s_static_prop_assign("__ElephcSessionState", "shutdown", e_cast(CastType::Bool, e_var("register_or_close"))),
                    s_return(e_bool(true)),
                ],
                vec![],
                None,
            ),
            s_if(
                e_binop(e_binop(e_binop(e_binop(e_binop(e_binop(e_var("handler_or_open"), BinOp::StrictEq, e_null()), BinOp::Or, e_binop(e_var("register_or_close"), BinOp::StrictEq, e_null())), BinOp::Or, e_binop(e_var("read"), BinOp::StrictEq, e_null())), BinOp::Or, e_binop(e_var("write"), BinOp::StrictEq, e_null())), BinOp::Or, e_binop(e_var("destroy"), BinOp::StrictEq, e_null())), BinOp::Or, e_binop(e_var("gc"), BinOp::StrictEq, e_null())),
                vec![
                    s_return(e_bool(false)),
                ],
                vec![],
                None,
            ),
            s_if(
                e_binop(e_call("__elephc_php_version_id", vec![]), BinOp::GtEq, e_int(80400)),
                vec![
                    s_expr(e_call("__elephc_web_trigger_error", vec![e_str("session_set_save_handler(): Providing individual callbacks instead of an object implementing SessionHandlerInterface is deprecated"), e_const("E_DEPRECATED")])),
                ],
                vec![],
                None,
            ),
            s_static_prop_assign("__ElephcSessionState", "handler", e_new("__ElephcCallableSessionHandler", vec![e_var("handler_or_open"), e_var("register_or_close"), e_var("read"), e_var("write"), e_var("destroy"), e_var("gc"), e_var("create_sid"), e_var("validate_id"), e_var("update_timestamp")])),
            s_static_prop_assign("__ElephcSessionState", "shutdown", e_bool(true)),
            s_return(e_bool(true)),
        ])
        .build()
}

/// `__elephc_session_encode` — transcribed from the PHP form.
fn decl_fn_elephc_session_encode() -> Stmt {
    function("__elephc_session_encode")
        .returns(t_union(vec![TypeExpr::Str, TypeExpr::False]))
        .body(vec![
            s_assign("__elephc_sh", e_call("elephc_web_session_get_serialize_handler", vec![])),
            s_if(
                e_binop(e_var("__elephc_sh"), BinOp::StrictEq, e_str("php_serialize")),
                vec![
                    s_return(e_call("serialize", vec![e_var("_SESSION")])),
                ],
                vec![],
                None,
            ),
            s_if(
                e_binop(e_var("__elephc_sh"), BinOp::StrictEq, e_str("php_binary")),
                vec![
                    s_assign("out", e_str("")),
                    s_foreach(e_var("_SESSION"), Some("k"), "v", vec![
                        s_assign("ks", e_cast(CastType::String, e_var("k"))),
                        s_if(
                            e_binop(e_call("strlen", vec![e_var("ks")]), BinOp::Gt, e_int(127)),
                            vec![
                                s_continue(1),
                            ],
                            vec![],
                            None,
                        ),
                        s_assign("out", e_binop(e_var("out"), BinOp::Concat, e_binop(e_binop(e_call("chr", vec![e_call("strlen", vec![e_var("ks")])]), BinOp::Concat, e_var("ks")), BinOp::Concat, e_call("serialize", vec![e_var("v")])))),
                    ]),
                    s_return(e_var("out")),
                ],
                vec![],
                None,
            ),
            s_assign("out", e_str("")),
            s_foreach(e_var("_SESSION"), Some("k"), "v", vec![
                s_assign("ks", e_cast(CastType::String, e_var("k"))),
                s_if(
                    e_binop(e_call("strpos", vec![e_var("ks"), e_str("|")]), BinOp::StrictNotEq, e_bool(false)),
                    vec![
                        s_if(
                            e_binop(e_call("__elephc_php_version_id", vec![]), BinOp::GtEq, e_int(80500)),
                            vec![
                                s_expr(e_call("__elephc_web_trigger_error", vec![e_binop(e_binop(e_str("session_encode(): Failed to write session data. Data contains invalid key \""), BinOp::Concat, e_var("ks")), BinOp::Concat, e_str("\"")), e_const("E_WARNING")])),
                            ],
                            vec![],
                            None,
                        ),
                        s_return(e_bool(false)),
                    ],
                    vec![],
                    None,
                ),
                s_assign("out", e_binop(e_var("out"), BinOp::Concat, e_binop(e_binop(e_var("ks"), BinOp::Concat, e_str("|")), BinOp::Concat, e_call("serialize", vec![e_var("v")])))),
            ]),
            s_return(e_var("out")),
        ])
        .build()
}

/// `__elephc_session_decode` — transcribed from the PHP form.
fn decl_fn_elephc_session_decode() -> Stmt {
    function("__elephc_session_decode")
        .param("raw", TypeExpr::Str)
        .returns(TypeExpr::Void)
        .body(vec![
            s_assign("__elephc_sh", e_call("elephc_web_session_get_serialize_handler", vec![])),
            s_if(
                e_binop(e_var("__elephc_sh"), BinOp::StrictEq, e_str("php_serialize")),
                vec![
                    s_assign("__elephc_decoded", e_call("unserialize", vec![e_var("raw")])),
                    s_if(
                        e_call("is_array", vec![e_var("__elephc_decoded")]),
                        vec![
                            s_assign("_SESSION", e_array(vec![])),
                            s_foreach(e_var("__elephc_decoded"), Some("__elephc_key"), "__elephc_value", vec![
                                s_array_assign("_SESSION", e_var("__elephc_key"), e_var("__elephc_value")),
                            ]),
                        ],
                        vec![],
                        None,
                    ),
                    s_return_void(),
                ],
                vec![],
                None,
            ),
            s_assign("__elephc_dec_len", e_call("strlen", vec![e_var("raw")])),
            s_assign("__elephc_dec_ptr", e_call("__elephc_session_stage_bytes", vec![e_var("raw")])),
            s_if(
                e_binop(e_var("__elephc_sh"), BinOp::StrictEq, e_str("php_binary")),
                vec![
                    s_assign("count", e_call("elephc_web_session_count_entries_bin_bytes", vec![e_var("__elephc_dec_ptr"), e_var("__elephc_dec_len")])),
                    s_for(Some(s_assign("i", e_int(0))), Some(e_binop(e_var("i"), BinOp::Lt, e_var("count"))), Some(s_expr(e_post_inc("i"))), vec![
                        s_assign("__elephc_key_ptr", e_call("elephc_web_session_entry_key_bin_bytes", vec![e_var("__elephc_dec_ptr"), e_var("__elephc_dec_len"), e_var("i")])),
                        s_assign("key", e_call("__elephc_session_copy_bytes", vec![e_var("__elephc_key_ptr"), e_call("elephc_web_session_data_len", vec![])])),
                        s_assign("__elephc_val_ptr", e_call("elephc_web_session_entry_value_bin_bytes", vec![e_var("__elephc_dec_ptr"), e_var("__elephc_dec_len"), e_var("i")])),
                        s_assign("val", e_call("__elephc_session_copy_bytes", vec![e_var("__elephc_val_ptr"), e_call("elephc_web_session_data_len", vec![])])),
                        s_array_assign("_SESSION", e_var("key"), e_call("unserialize", vec![e_var("val")])),
                    ]),
                    s_return_void(),
                ],
                vec![],
                None,
            ),
            s_assign("count", e_call("elephc_web_session_count_entries_bytes", vec![e_var("__elephc_dec_ptr"), e_var("__elephc_dec_len")])),
            s_for(Some(s_assign("i", e_int(0))), Some(e_binop(e_var("i"), BinOp::Lt, e_var("count"))), Some(s_expr(e_post_inc("i"))), vec![
                s_assign("__elephc_key_ptr", e_call("elephc_web_session_entry_key_bytes", vec![e_var("__elephc_dec_ptr"), e_var("__elephc_dec_len"), e_var("i")])),
                s_assign("key", e_call("__elephc_session_copy_bytes", vec![e_var("__elephc_key_ptr"), e_call("elephc_web_session_data_len", vec![])])),
                s_assign("__elephc_val_ptr", e_call("elephc_web_session_entry_value_bytes", vec![e_var("__elephc_dec_ptr"), e_var("__elephc_dec_len"), e_var("i")])),
                s_assign("val", e_call("__elephc_session_copy_bytes", vec![e_var("__elephc_val_ptr"), e_call("elephc_web_session_data_len", vec![])])),
                s_array_assign("_SESSION", e_var("key"), e_call("unserialize", vec![e_var("val")])),
            ]),
        ])
        .build()
}

/// `__elephc_session_send_cookie` — transcribed from the PHP form.
fn decl_fn_elephc_session_send_cookie() -> Stmt {
    function("__elephc_session_send_cookie")
        .param_default("fn", TypeExpr::Str, e_str("session_start"))
        .returns(TypeExpr::Bool)
        .body(vec![
            s_assign("__elephc_sent_file", e_str("")),
            s_assign("__elephc_sent_line", e_int(0)),
            s_if(
                e_call("headers_sent", vec![e_var("__elephc_sent_file"), e_var("__elephc_sent_line")]),
                vec![
                    s_expr(e_call("__elephc_web_trigger_error", vec![
                        e_binop(e_binop(e_binop(e_binop(e_var("fn"),
                            BinOp::Concat, e_str("(): Session cookie cannot be sent after headers have already been sent (sent from ")),
                            BinOp::Concat, e_var("__elephc_sent_file")),
                            BinOp::Concat, e_str(" on line ")),
                            BinOp::Concat, e_binop(e_cast(CastType::String, e_var("__elephc_sent_line")), BinOp::Concat, e_str(")"))),
                        e_const("E_WARNING"),
                    ])),
                    // php 8.5.10 (`php -n -S`): the refusal fails the start (`false`, status NONE).
                    s_return(e_bool(false)),
                ],
                vec![],
                None,
            ),
            s_assign("name", e_call("elephc_web_session_get_name", vec![])),
            s_assign("id", e_call("elephc_web_session_get_id", vec![])),
            s_assign("lifetime", e_call("elephc_web_session_get_cookie_lifetime", vec![])),
            s_assign("path", e_call("elephc_web_session_get_cookie_path", vec![])),
            s_assign("domain", e_call("elephc_web_session_get_cookie_domain", vec![])),
            s_assign("secure", e_cast(CastType::Bool, e_call("elephc_web_session_get_cookie_secure", vec![]))),
            s_assign("partitioned", e_cast(CastType::Bool, e_call("elephc_web_session_get_cookie_partitioned", vec![]))),
            s_assign("httponly", e_cast(CastType::Bool, e_call("elephc_web_session_get_cookie_httponly", vec![]))),
            s_assign("samesite", e_call("elephc_web_session_get_cookie_samesite", vec![])),
            s_if(
                e_binop(e_var("partitioned"), BinOp::And, e_not(e_var("secure"))),
                vec![
                    s_expr(e_call("__elephc_web_trigger_error", vec![e_str("session_start(): Partitioned session cookie cannot be used without also configuring it as secure"), e_const("E_WARNING")])),
                    s_return(e_bool(false)),
                ],
                vec![],
                None,
            ),
            s_assign("cookie", e_binop(e_binop(e_var("name"), BinOp::Concat, e_str("=")), BinOp::Concat, e_var("id"))),
            s_if(
                e_binop(e_var("lifetime"), BinOp::Gt, e_int(0)),
                vec![
                    s_assign("cookie", e_binop(e_var("cookie"), BinOp::Concat, e_binop(e_binop(e_str("; expires="), BinOp::Concat, e_call("gmdate", vec![e_str("D, d-M-Y H:i:s"), e_binop(e_call("time", vec![]), BinOp::Add, e_var("lifetime"))])), BinOp::Concat, e_str(" GMT")))),
                    s_assign("cookie", e_binop(e_var("cookie"), BinOp::Concat, e_binop(e_str("; Max-Age="), BinOp::Concat, e_var("lifetime")))),
                ],
                vec![],
                None,
            ),
            s_if(
                e_binop(e_var("path"), BinOp::StrictNotEq, e_str("")),
                vec![
                    s_assign("cookie", e_binop(e_var("cookie"), BinOp::Concat, e_binop(e_str("; path="), BinOp::Concat, e_var("path")))),
                ],
                vec![],
                None,
            ),
            s_if(
                e_binop(e_var("domain"), BinOp::StrictNotEq, e_str("")),
                vec![
                    s_assign("cookie", e_binop(e_var("cookie"), BinOp::Concat, e_binop(e_str("; domain="), BinOp::Concat, e_var("domain")))),
                ],
                vec![],
                None,
            ),
            s_if(
                e_var("secure"),
                vec![
                    s_assign("cookie", e_binop(e_var("cookie"), BinOp::Concat, e_str("; secure"))),
                ],
                vec![],
                None,
            ),
            s_if(
                e_var("partitioned"),
                vec![
                    s_assign("cookie", e_binop(e_var("cookie"), BinOp::Concat, e_str("; Partitioned"))),
                ],
                vec![],
                None,
            ),
            s_if(
                e_var("httponly"),
                vec![
                    s_assign("cookie", e_binop(e_var("cookie"), BinOp::Concat, e_str("; HttpOnly"))),
                ],
                vec![],
                None,
            ),
            s_if(
                e_binop(e_var("samesite"), BinOp::StrictNotEq, e_str("")),
                vec![
                    s_assign("cookie", e_binop(e_var("cookie"), BinOp::Concat, e_binop(e_str("; SameSite="), BinOp::Concat, e_var("samesite")))),
                ],
                vec![],
                None,
            ),
            // php sends one session cookie per response, the last.
            s_expr(e_call("elephc_web_remove_cookie", vec![e_var("name")])),
            s_expr(e_suppress(e_call("header", vec![e_binop(e_str("Set-Cookie: "), BinOp::Concat, e_var("cookie")), e_bool(false)]))),
            s_return(e_bool(true)),
        ])
        .build()
}

/// `__elephc_session_send_cache_headers` — transcribed from the PHP form.
fn decl_fn_elephc_session_send_cache_headers() -> Stmt {
    function("__elephc_session_send_cache_headers")
        .returns(TypeExpr::Bool)
        .body(vec![
            s_assign("limiter", e_call("elephc_web_session_get_cache_limiter", vec![])),
            // php refuses a non-empty cache limiter once output was sent and fails the start.
            s_assign("__elephc_sent_file", e_str("")),
            s_assign("__elephc_sent_line", e_int(0)),
            s_if(
                e_binop(
                    e_binop(e_var("limiter"), BinOp::StrictNotEq, e_str("")),
                    BinOp::And,
                    e_call("headers_sent", vec![e_var("__elephc_sent_file"), e_var("__elephc_sent_line")]),
                ),
                vec![
                    s_expr(e_call("__elephc_web_trigger_error", vec![
                        e_binop(e_binop(e_binop(
                            e_str("session_start(): Session cache limiter cannot be sent after headers have already been sent (sent from "),
                            BinOp::Concat, e_var("__elephc_sent_file")),
                            BinOp::Concat, e_str(" on line ")),
                            BinOp::Concat, e_binop(e_cast(CastType::String, e_var("__elephc_sent_line")), BinOp::Concat, e_str(")"))),
                        e_const("E_WARNING"),
                    ])),
                    s_return(e_bool(false)),
                ],
                vec![],
                None,
            ),
            s_if(
                e_binop(e_var("limiter"), BinOp::StrictEq, e_str("nocache")),
                vec![
                    s_expr(e_suppress(e_call("header", vec![e_str("Expires: Thu, 19 Nov 1981 08:52:00 GMT")]))),
                    s_expr(e_suppress(e_call("header", vec![e_str("Cache-Control: no-store, no-cache, must-revalidate")]))),
                    s_expr(e_suppress(e_call("header", vec![e_str("Pragma: no-cache")]))),
                ],
                vec![
                (e_binop(e_var("limiter"), BinOp::StrictEq, e_str("public")), vec![
                    s_assign("expire", e_call("elephc_web_session_get_cache_expire", vec![])),
                    s_expr(e_suppress(e_call("header", vec![e_binop(e_binop(e_str("Expires: "), BinOp::Concat, e_call("gmdate", vec![e_str("D, d M Y H:i:s"), e_binop(e_call("time", vec![]), BinOp::Add, e_binop(e_var("expire"), BinOp::Mul, e_int(60)))])), BinOp::Concat, e_str(" GMT"))]))),
                    s_expr(e_suppress(e_call("header", vec![e_binop(e_str("Cache-Control: public, max-age="), BinOp::Concat, e_binop(e_var("expire"), BinOp::Mul, e_int(60)))]))),
                    s_expr(e_suppress(e_call("header", vec![e_binop(e_binop(e_str("Last-Modified: "), BinOp::Concat, e_call("gmdate", vec![e_str("D, d M Y H:i:s"), e_call("time", vec![])])), BinOp::Concat, e_str(" GMT"))]))),
                ]),
                (e_binop(e_var("limiter"), BinOp::StrictEq, e_str("private")), vec![
                    s_assign("expire", e_call("elephc_web_session_get_cache_expire", vec![])),
                    s_expr(e_suppress(e_call("header", vec![e_str("Expires: Thu, 19 Nov 1981 08:52:00 GMT")]))),
                    s_expr(e_suppress(e_call("header", vec![e_binop(e_str("Cache-Control: private, max-age="), BinOp::Concat, e_binop(e_var("expire"), BinOp::Mul, e_int(60)))]))),
                    s_expr(e_suppress(e_call("header", vec![e_binop(e_binop(e_str("Last-Modified: "), BinOp::Concat, e_call("gmdate", vec![e_str("D, d M Y H:i:s"), e_call("time", vec![])])), BinOp::Concat, e_str(" GMT"))]))),
                ]),
                (e_binop(e_var("limiter"), BinOp::StrictEq, e_str("private_no_expire")), vec![
                    s_assign("expire", e_call("elephc_web_session_get_cache_expire", vec![])),
                    s_expr(e_suppress(e_call("header", vec![e_binop(e_str("Cache-Control: private, max-age="), BinOp::Concat, e_binop(e_var("expire"), BinOp::Mul, e_int(60)))]))),
                    s_expr(e_suppress(e_call("header", vec![e_binop(e_binop(e_str("Last-Modified: "), BinOp::Concat, e_call("gmdate", vec![e_str("D, d M Y H:i:s"), e_call("time", vec![])])), BinOp::Concat, e_str(" GMT"))]))),
                ]),
            ],
                None,
            ),
            s_return(e_bool(true)),
        ])
        .build()
}

/// `__elephc_ini_session_keys` — transcribed from the PHP form.
fn decl_fn_elephc_ini_session_keys() -> Stmt {
    function("__elephc_ini_session_keys")
        .returns(t_array())
        .body(vec![
            s_if(
                e_binop(e_call("__elephc_php_version_id", vec![]), BinOp::Lt, e_int(80500)),
                vec![
                    s_return(e_array(vec![e_str("session.name"), e_str("session.save_path"), e_str("session.save_handler"), e_str("session.cache_limiter"), e_str("session.cache_expire"), e_str("session.cookie_lifetime"), e_str("session.cookie_path"), e_str("session.cookie_domain"), e_str("session.cookie_secure"), e_str("session.cookie_httponly"), e_str("session.cookie_samesite"), e_str("session.use_cookies"), e_str("session.use_strict_mode"), e_str("session.use_only_cookies"), e_str("session.lazy_write"), e_str("session.use_trans_sid"), e_str("session.referer_check"), e_str("session.trans_sid_tags"), e_str("session.trans_sid_hosts"), e_str("session.serialize_handler"), e_str("session.gc_probability"), e_str("session.gc_divisor"), e_str("session.gc_maxlifetime"), e_str("session.sid_length"), e_str("session.sid_bits_per_character"), e_str("session.auto_start"), e_str("session.upload_progress.enabled"), e_str("session.upload_progress.cleanup"), e_str("session.upload_progress.prefix"), e_str("session.upload_progress.name"), e_str("session.upload_progress.freq"), e_str("session.upload_progress.min_freq")])),
                ],
                vec![],
                None,
            ),
            s_return(e_array(vec![e_str("session.name"), e_str("session.save_path"), e_str("session.save_handler"), e_str("session.cache_limiter"), e_str("session.cache_expire"), e_str("session.cookie_lifetime"), e_str("session.cookie_path"), e_str("session.cookie_domain"), e_str("session.cookie_secure"), e_str("session.cookie_partitioned"), e_str("session.cookie_httponly"), e_str("session.cookie_samesite"), e_str("session.use_cookies"), e_str("session.use_strict_mode"), e_str("session.use_only_cookies"), e_str("session.lazy_write"), e_str("session.use_trans_sid"), e_str("session.referer_check"), e_str("session.trans_sid_tags"), e_str("session.trans_sid_hosts"), e_str("session.serialize_handler"), e_str("session.gc_probability"), e_str("session.gc_divisor"), e_str("session.gc_maxlifetime"), e_str("session.sid_length"), e_str("session.sid_bits_per_character"), e_str("session.auto_start"), e_str("session.upload_progress.enabled"), e_str("session.upload_progress.cleanup"), e_str("session.upload_progress.prefix"), e_str("session.upload_progress.name"), e_str("session.upload_progress.freq"), e_str("session.upload_progress.min_freq")])),
        ])
        .build()
}

/// `ini_restore` — web declaration that enforces the 8.5.13 session guard.
///
/// The version prelude injects the same function for CLI builds; in a web build this
/// declaration runs first and wins the redeclaration guard, so `ini_restore('session.*')`
/// reaches the upload-progress rule before the no-op session restore. The rule only fires
/// for an entry already marked modified, matching `zend_restore_ini_entry_cb()`. The shared
/// Core and mbstring restores stay identical to the CLI declaration.
fn decl_fn_ini_restore() -> Stmt {
    function("ini_restore")
        .param("option", TypeExpr::Str)
        .returns(TypeExpr::Void)
        .body(vec![
            s_global("__elephc_zip_open_basedir"),
            s_if(
                e_binop(
                    e_binop(
                        e_binop(
                            e_call("__elephc_is_session_ini", vec![e_var("option")]),
                            BinOp::And,
                            not_url_scanner_trans_sid_option("option", "session."),
                        ),
                        BinOp::And,
                        e_binop(
                            e_call("elephc_web_session_get_upload_progress_enabled", vec![]),
                            BinOp::StrictEq,
                            e_int(1),
                        ),
                    ),
                    BinOp::And,
                    e_call(
                        "isset",
                        vec![e_index(
                            e_static_prop("__ElephcSessionState", "modifiedIni"),
                            e_var("option"),
                        )],
                    ),
                ),
                vec![s_throw(e_new(
                    "Error",
                    vec![e_str(
                        "Session ini settings cannot be changed at runtime when session.upload_progress.enabled is On",
                    )],
                ))],
                vec![],
                None,
            ),
            crate::shared_ini_prelude::memory_limit_restore(),
            crate::shared_ini_prelude::directive(
                elephc_builtin_contract::mbstring_abi::ini::INI_RESTORE,
            ),
        ])
        .build()
}

/// `__elephc_is_session_ini` — transcribed from the PHP form.
fn decl_fn_elephc_is_session_ini() -> Stmt {
    function("__elephc_is_session_ini")
        .param("option", TypeExpr::Str)
        .returns(TypeExpr::Bool)
        .body(vec![
            s_foreach(e_call("__elephc_ini_session_keys", vec![]), None, "__elephc_ik", vec![
                s_if(
                    e_binop(e_var("__elephc_ik"), BinOp::StrictEq, e_var("option")),
                    vec![
                        s_return(e_bool(true)),
                    ],
                    vec![],
                    None,
                ),
            ]),
            s_return(e_bool(false)),
        ])
        .build()
}

/// `__elephc_ini_get_raw` — transcribed from the PHP form.
fn decl_fn_elephc_ini_get_raw() -> Stmt {
    function("__elephc_ini_get_raw")
        .param("key", TypeExpr::Str)
        .returns(TypeExpr::Str)
        .body(vec![
            s_if(
                e_binop(e_var("key"), BinOp::StrictEq, e_str("session.name")),
                vec![
                    s_return(e_call("elephc_web_session_get_name", vec![])),
                ],
                vec![],
                None,
            ),
            s_if(
                e_binop(e_var("key"), BinOp::StrictEq, e_str("session.save_path")),
                vec![
                    s_return(e_call("elephc_web_session_get_save_path", vec![])),
                ],
                vec![],
                None,
            ),
            s_if(
                e_binop(e_var("key"), BinOp::StrictEq, e_str("session.save_handler")),
                vec![
                    s_return(e_cast(CastType::String, e_call("session_module_name", vec![]))),
                ],
                vec![],
                None,
            ),
            s_if(
                e_binop(e_var("key"), BinOp::StrictEq, e_str("session.cache_limiter")),
                vec![
                    s_return(e_call("elephc_web_session_get_cache_limiter", vec![])),
                ],
                vec![],
                None,
            ),
            s_if(
                e_binop(e_var("key"), BinOp::StrictEq, e_str("session.cookie_path")),
                vec![
                    s_return(e_call("elephc_web_session_get_cookie_path", vec![])),
                ],
                vec![],
                None,
            ),
            s_if(
                e_binop(e_var("key"), BinOp::StrictEq, e_str("session.cookie_domain")),
                vec![
                    s_return(e_call("elephc_web_session_get_cookie_domain", vec![])),
                ],
                vec![],
                None,
            ),
            s_if(
                e_binop(e_var("key"), BinOp::StrictEq, e_str("session.cookie_samesite")),
                vec![
                    s_return(e_call("elephc_web_session_get_cookie_samesite", vec![])),
                ],
                vec![],
                None,
            ),
            s_if(
                e_binop(e_var("key"), BinOp::StrictEq, e_str("session.serialize_handler")),
                vec![
                    s_return(e_call("elephc_web_session_get_serialize_handler", vec![])),
                ],
                vec![],
                None,
            ),
            s_if(
                e_binop(e_var("key"), BinOp::StrictEq, e_str("session.referer_check")),
                vec![
                    s_return(e_call("elephc_web_session_get_referer_check", vec![])),
                ],
                vec![],
                None,
            ),
            s_if(
                e_binop(e_var("key"), BinOp::StrictEq, e_str("session.trans_sid_tags")),
                vec![
                    s_return(e_call("elephc_web_session_get_trans_sid_tags", vec![])),
                ],
                vec![],
                None,
            ),
            s_if(
                e_binop(e_var("key"), BinOp::StrictEq, e_str("session.trans_sid_hosts")),
                vec![
                    s_return(e_call("elephc_web_session_get_trans_sid_hosts", vec![])),
                ],
                vec![],
                None,
            ),
            s_if(
                e_binop(e_var("key"), BinOp::StrictEq, e_str("session.upload_progress.prefix")),
                vec![
                    s_return(e_call("elephc_web_session_get_upload_progress_prefix", vec![])),
                ],
                vec![],
                None,
            ),
            s_if(
                e_binop(e_var("key"), BinOp::StrictEq, e_str("session.upload_progress.name")),
                vec![
                    s_return(e_call("elephc_web_session_get_upload_progress_name", vec![])),
                ],
                vec![],
                None,
            ),
            s_if(
                e_binop(e_var("key"), BinOp::StrictEq, e_str("session.upload_progress.freq")),
                vec![
                    s_return(e_call("elephc_web_session_get_upload_progress_freq", vec![])),
                ],
                vec![],
                None,
            ),
            s_if(
                e_binop(e_var("key"), BinOp::StrictEq, e_str("session.upload_progress.min_freq")),
                vec![
                    s_return(e_call("elephc_web_session_get_upload_progress_min_freq", vec![])),
                ],
                vec![],
                None,
            ),
            s_if(
                e_binop(e_var("key"), BinOp::StrictEq, e_str("session.cache_expire")),
                vec![
                    s_return(e_cast(CastType::String, e_call("elephc_web_session_get_cache_expire", vec![]))),
                ],
                vec![],
                None,
            ),
            s_if(
                e_binop(e_var("key"), BinOp::StrictEq, e_str("session.cookie_lifetime")),
                vec![
                    s_return(e_cast(CastType::String, e_call("elephc_web_session_get_cookie_lifetime", vec![]))),
                ],
                vec![],
                None,
            ),
            s_if(
                e_binop(e_var("key"), BinOp::StrictEq, e_str("session.gc_probability")),
                vec![
                    s_return(e_cast(CastType::String, e_call("elephc_web_session_get_gc_probability", vec![]))),
                ],
                vec![],
                None,
            ),
            s_if(
                e_binop(e_var("key"), BinOp::StrictEq, e_str("session.gc_divisor")),
                vec![
                    s_return(e_cast(CastType::String, e_call("elephc_web_session_get_gc_divisor", vec![]))),
                ],
                vec![],
                None,
            ),
            s_if(
                e_binop(e_var("key"), BinOp::StrictEq, e_str("session.gc_maxlifetime")),
                vec![
                    s_return(e_cast(CastType::String, e_call("elephc_web_session_get_gc_maxlifetime", vec![]))),
                ],
                vec![],
                None,
            ),
            s_if(
                e_binop(e_var("key"), BinOp::StrictEq, e_str("session.sid_length")),
                vec![
                    s_return(e_cast(CastType::String, e_call("elephc_web_session_get_sid_length", vec![]))),
                ],
                vec![],
                None,
            ),
            s_if(
                e_binop(e_var("key"), BinOp::StrictEq, e_str("session.sid_bits_per_character")),
                vec![
                    s_return(e_cast(CastType::String, e_call("elephc_web_session_get_sid_bits_per_character", vec![]))),
                ],
                vec![],
                None,
            ),
            s_if(
                e_binop(e_var("key"), BinOp::StrictEq, e_str("session.cookie_secure")),
                vec![
                    s_return(e_call("__elephc_session_bool_text", vec![e_str("session.cookie_secure"), e_call("elephc_web_session_get_cookie_secure", vec![])])),
                ],
                vec![],
                None,
            ),
            s_if(
                e_binop(e_var("key"), BinOp::StrictEq, e_str("session.cookie_partitioned")),
                vec![
                    s_return(e_call("__elephc_session_bool_text", vec![e_str("session.cookie_partitioned"), e_call("elephc_web_session_get_cookie_partitioned", vec![])])),
                ],
                vec![],
                None,
            ),
            s_if(
                e_binop(e_var("key"), BinOp::StrictEq, e_str("session.cookie_httponly")),
                vec![
                    s_return(e_call("__elephc_session_bool_text", vec![e_str("session.cookie_httponly"), e_call("elephc_web_session_get_cookie_httponly", vec![])])),
                ],
                vec![],
                None,
            ),
            s_if(
                e_binop(e_var("key"), BinOp::StrictEq, e_str("session.use_strict_mode")),
                vec![
                    s_return(e_call("__elephc_session_bool_text", vec![e_str("session.use_strict_mode"), e_call("elephc_web_session_get_strict_mode", vec![])])),
                ],
                vec![],
                None,
            ),
            s_if(
                e_binop(e_var("key"), BinOp::StrictEq, e_str("session.use_cookies")),
                vec![
                    s_return(e_call("__elephc_session_bool_text", vec![e_str("session.use_cookies"), e_call("elephc_web_session_get_use_cookies", vec![])])),
                ],
                vec![],
                None,
            ),
            s_if(
                e_binop(e_var("key"), BinOp::StrictEq, e_str("session.use_only_cookies")),
                vec![
                    s_return(e_call("__elephc_session_bool_text", vec![e_str("session.use_only_cookies"), e_call("elephc_web_session_get_use_only_cookies", vec![])])),
                ],
                vec![],
                None,
            ),
            s_if(
                e_binop(e_var("key"), BinOp::StrictEq, e_str("session.lazy_write")),
                vec![
                    s_return(e_call("__elephc_session_bool_text", vec![e_str("session.lazy_write"), e_call("elephc_web_session_get_lazy_write", vec![])])),
                ],
                vec![],
                None,
            ),
            s_if(
                e_binop(e_var("key"), BinOp::StrictEq, e_str("session.use_trans_sid")),
                vec![
                    s_return(e_call("__elephc_session_bool_text", vec![e_str("session.use_trans_sid"), e_call("elephc_web_session_get_use_trans_sid", vec![])])),
                ],
                vec![],
                None,
            ),
            s_if(
                e_binop(e_var("key"), BinOp::StrictEq, e_str("session.upload_progress.enabled")),
                vec![
                    s_return(e_ternary(e_binop(e_call("elephc_web_session_get_upload_progress_enabled", vec![]), BinOp::StrictEq, e_int(1)), e_str("1"), e_str("0"))),
                ],
                vec![],
                None,
            ),
            s_if(
                e_binop(e_var("key"), BinOp::StrictEq, e_str("session.upload_progress.cleanup")),
                vec![
                    s_return(e_ternary(e_binop(e_call("elephc_web_session_get_upload_progress_cleanup", vec![]), BinOp::StrictEq, e_int(1)), e_str("1"), e_str("0"))),
                ],
                vec![],
                None,
            ),
            s_if(
                e_binop(e_var("key"), BinOp::StrictEq, e_str("session.auto_start")),
                vec![
                    s_return(e_ternary(e_binop(e_call("elephc_web_session_get_auto_start", vec![]), BinOp::StrictEq, e_int(1)), e_str("1"), e_str("0"))),
                ],
                vec![],
                None,
            ),
            s_return(e_str("")),
        ])
        .build()
}

/// `ini_get` — transcribed from the PHP form.
fn decl_fn_ini_get() -> Stmt {
    function("ini_get")
        .param("option", TypeExpr::Str)
        .returns(t_union(vec![TypeExpr::Str, TypeExpr::False]))
        .body(vec![
            crate::shared_ini_prelude::directive(elephc_builtin_contract::mbstring_abi::ini::INI_GET),
            crate::shared_ini_prelude::memory_limit_get(),
            s_assign("__elephc_oc", e_call("__elephc_opcache_ini_string", vec![e_var("option")])),
            s_if(
                e_binop(e_var("__elephc_oc"), BinOp::StrictNotEq, e_bool(false)),
                vec![
                    s_return(e_var("__elephc_oc")),
                ],
                vec![],
                None,
            ),
            s_if(
                e_not(e_call("__elephc_is_session_ini", vec![e_var("option")])),
                vec![
                    s_return(e_bool(false)),
                ],
                vec![],
                None,
            ),
            s_return(e_call("__elephc_ini_get_raw", vec![e_var("option")])),
        ])
        .build()
}

/// `__elephc_session_ini_perdir` — transcribed from the PHP form.
fn decl_fn_elephc_session_ini_perdir() -> Stmt {
    function("__elephc_session_ini_perdir")
        .param("option", TypeExpr::Str)
        .returns(TypeExpr::Bool)
        .body(vec![
            s_return(e_binop(e_binop(e_binop(e_binop(e_binop(e_binop(e_binop(e_var("option"), BinOp::StrictEq, e_str("session.auto_start")), BinOp::Or, e_binop(e_var("option"), BinOp::StrictEq, e_str("session.upload_progress.enabled"))), BinOp::Or, e_binop(e_var("option"), BinOp::StrictEq, e_str("session.upload_progress.cleanup"))), BinOp::Or, e_binop(e_var("option"), BinOp::StrictEq, e_str("session.upload_progress.prefix"))), BinOp::Or, e_binop(e_var("option"), BinOp::StrictEq, e_str("session.upload_progress.name"))), BinOp::Or, e_binop(e_var("option"), BinOp::StrictEq, e_str("session.upload_progress.freq"))), BinOp::Or, e_binop(e_var("option"), BinOp::StrictEq, e_str("session.upload_progress.min_freq")))),
        ])
        .build()
}

/// `__elephc_session_ini_bool` — transcribed from the PHP form.
fn decl_fn_elephc_session_ini_bool() -> Stmt {
    function("__elephc_session_ini_bool")
        .param("value", t_mixed())
        .returns(TypeExpr::Int)
        .body(vec![
            s_if(
                e_call("is_string", vec![e_var("value")]),
                vec![
                    s_assign("__elephc_bv", e_call("strtolower", vec![e_call("trim", vec![e_var("value")])])),
                    s_if(
                        e_binop(e_binop(e_binop(e_binop(e_binop(e_binop(e_var("__elephc_bv"), BinOp::StrictEq, e_str("")), BinOp::Or, e_binop(e_var("__elephc_bv"), BinOp::StrictEq, e_str("0"))), BinOp::Or, e_binop(e_var("__elephc_bv"), BinOp::StrictEq, e_str("off"))), BinOp::Or, e_binop(e_var("__elephc_bv"), BinOp::StrictEq, e_str("no"))), BinOp::Or, e_binop(e_var("__elephc_bv"), BinOp::StrictEq, e_str("false"))), BinOp::Or, e_binop(e_var("__elephc_bv"), BinOp::StrictEq, e_str("none"))),
                        vec![
                            s_return(e_int(0)),
                        ],
                        vec![],
                        None,
                    ),
                    s_return(e_int(1)),
                ],
                vec![],
                None,
            ),
            s_return(e_ternary(e_var("value"), e_int(1), e_int(0))),
        ])
        .build()
}

/// `__elephc_session_bool_text(option, flag)`: what `ini_get()` answers for a boolean `session.*`
/// directive. php stores the string `ini_set()` was given and derives the flag from it, so the
/// text the script set wins for as long as it still parses to the current flag; otherwise the
/// canonical `"1"` / `"0"` (php's default for an off directive is `"0"`).
fn decl_fn_elephc_session_bool_text() -> Stmt {
    function("__elephc_session_bool_text")
        .param("option", TypeExpr::Str)
        .param("flag", TypeExpr::Int)
        .returns(TypeExpr::Str)
        .body(vec![
            s_if(
                e_binop(e_call("elephc_web_session_bool_text_has", vec![e_var("option")]), BinOp::StrictEq, e_int(1)),
                vec![
                    s_assign("text", e_call("elephc_web_session_bool_text_get", vec![e_var("option")])),
                    s_if(
                        e_binop(e_call("__elephc_session_ini_bool", vec![e_var("text")]), BinOp::StrictEq, e_var("flag")),
                        vec![s_return(e_var("text"))],
                        vec![],
                        None,
                    ),
                ],
                vec![],
                None,
            ),
            s_return(e_ternary(e_binop(e_var("flag"), BinOp::StrictEq, e_int(1)), e_str("1"), e_str("0"))),
        ])
        .build()
}

/// `__elephc_session_remember_bool_text(option, value)`: the one entry point that stores the text a
/// boolean `session.*` directive was given. `ini_set()` and the options of `session_start()` both
/// call it, after the flag setter (which clears the previous text). php keeps the string it was
/// handed (`false` becomes `""`), and `ini_get()` reads it back through `__elephc_session_bool_text`.
fn decl_fn_elephc_session_remember_bool_text() -> Stmt {
    function("__elephc_session_remember_bool_text")
        .param("option", TypeExpr::Str)
        .param("value", t_mixed())
        .returns(TypeExpr::Void)
        .body(vec![
            s_if(
                e_binop(e_binop(e_binop(e_binop(e_binop(e_binop(e_binop(e_binop(e_var("option"), BinOp::StrictEq, e_str("session.cookie_secure")), BinOp::Or, e_binop(e_var("option"), BinOp::StrictEq, e_str("session.cookie_partitioned"))), BinOp::Or, e_binop(e_var("option"), BinOp::StrictEq, e_str("session.cookie_httponly"))), BinOp::Or, e_binop(e_var("option"), BinOp::StrictEq, e_str("session.use_strict_mode"))), BinOp::Or, e_binop(e_var("option"), BinOp::StrictEq, e_str("session.use_cookies"))), BinOp::Or, e_binop(e_var("option"), BinOp::StrictEq, e_str("session.use_only_cookies"))), BinOp::Or, e_binop(e_var("option"), BinOp::StrictEq, e_str("session.lazy_write"))), BinOp::Or, e_binop(e_var("option"), BinOp::StrictEq, e_str("session.use_trans_sid"))),
                vec![
                    s_expr(e_call("elephc_web_session_bool_text_set", vec![e_var("option"), e_cast(CastType::String, e_var("value"))])),
                ],
                vec![],
                None,
            ),
        ])
        .build()
}

fn decl_extern_session_bool_text_set() -> Stmt {
    extern_fn("elephc_web_session_bool_text_set", "elephc_web")
        .param("option", CType::Str)
        .param("value", CType::Str)
        .returns(CType::Void)
        .build()
}

fn decl_extern_session_bool_text_has() -> Stmt {
    extern_fn("elephc_web_session_bool_text_has", "elephc_web")
        .param("option", CType::Str)
        .returns(CType::Int)
        .build()
}

fn decl_extern_session_bool_text_get() -> Stmt {
    extern_fn("elephc_web_session_bool_text_get", "elephc_web")
        .param("option", CType::Str)
        .returns(CType::Str)
        .build()
}

/// `__elephc_session_name_valid` — transcribed from the PHP form.
fn decl_fn_elephc_session_name_valid() -> Stmt {
    function("__elephc_session_name_valid")
        .param("name", TypeExpr::Str)
        .returns(TypeExpr::Bool)
        .body(vec![
            s_if(
                e_binop(e_binop(e_binop(e_var("name"), BinOp::StrictEq, e_str("")), BinOp::Or, e_binop(e_call("strpos", vec![e_var("name"), e_str("\0")]), BinOp::StrictNotEq, e_bool(false))), BinOp::Or, e_call("is_numeric", vec![e_var("name")])),
                vec![
                    s_return(e_bool(false)),
                ],
                vec![],
                None,
            ),
            s_foreach(e_array(vec![e_str("="), e_str(","), e_str(";"), e_str("."), e_str("["), e_str(" "), e_str("\t"), e_str("\r"), e_str("\n"), e_str("\u{b}"), e_str("\u{c}")]), None, "__elephc_nc", vec![
                s_if(
                    e_binop(e_call("strpos", vec![e_var("name"), e_var("__elephc_nc")]), BinOp::StrictNotEq, e_bool(false)),
                    vec![
                        s_return(e_bool(false)),
                    ],
                    vec![],
                    None,
                ),
            ]),
            s_return(e_bool(true)),
        ])
        .build()
}

/// `ini_set` — transcribed from the PHP form.
///
/// The `opcache.*` directives elephc's runtime script cache actually reads are handled
/// FIRST, by the same arms the CLI wrapper uses, and only then does the blanket
/// `opcache.*` refusal below apply to the rest. Without that order a `--web` binary would
/// answer `false` for `opcache.revalidate_freq` while the identical CLI binary honoured
/// it — the two surfaces disagreeing about the same directive.
fn decl_fn_ini_set() -> Stmt {
    // Core and mbstring directives first, as main routes them; they share no name with the
    // `opcache.*` arms below, so the order between the two only mirrors main's.
    let mut body = vec![
        s_global("__elephc_zip_open_basedir"),
        crate::shared_ini_prelude::directive(elephc_builtin_contract::mbstring_abi::ini::INI_SET),
        crate::shared_ini_prelude::memory_limit_set(true),
    ];
    body.extend(opcache_prelude::build::opcache_ini_set_arms());
    body.extend(vec![
            s_assign("old", e_str("")),
            s_if(
                e_binop(e_call("__elephc_opcache_ini_string", vec![e_var("option")]), BinOp::StrictNotEq, e_bool(false)),
                vec![
                    s_return(e_bool(false)),
                ],
                vec![],
                None,
            ),
            s_if(
                e_not(e_call("__elephc_is_session_ini", vec![e_var("option")])),
                vec![
                    s_return(e_bool(false)),
                ],
                vec![],
                None,
            ),
            s_if(
                e_call("__elephc_session_ini_perdir", vec![e_var("option")]),
                vec![
                    s_return(e_bool(false)),
                ],
                vec![],
                None,
            ),
            // php-src marks the ini entry modified before its modify handler runs, so
            // even a rejected change makes a later ini_restore() call the handler.
            session_ini_mark_modified(e_var("option")),
            // PHP 8.5.13 (CVE-2026-115560): while upload progress is enabled, a
            // runtime session setting change could make the progress record be
            // read back with a different serializer. Reject every such change.
            s_if(
                e_binop(
                    not_url_scanner_trans_sid_option("option", "session."),
                    BinOp::And,
                    e_binop(e_call("elephc_web_session_get_upload_progress_enabled", vec![]), BinOp::StrictEq, e_int(1)),
                ),
                vec![
                    s_throw(e_new("Error", vec![e_str("Session ini settings cannot be changed at runtime when session.upload_progress.enabled is On")])),
                ],
                vec![],
                None,
            ),
            // php-src runs the upload-progress rule first; an active session only
            // reaches its own failure once that rule has not thrown.
            s_if(
                e_binop(e_call("elephc_web_session_get_status", vec![]), BinOp::StrictEq, e_const("PHP_SESSION_ACTIVE")),
                vec![
                    s_return(e_bool(false)),
                ],
                vec![],
                None,
            ),
            s_if(
                e_binop(e_binop(e_var("option"), BinOp::StrictEq, e_str("session.name")), BinOp::And, e_not(e_call("__elephc_session_name_valid", vec![e_cast(CastType::String, e_var("value"))]))),
                vec![
                    s_return(e_bool(false)),
                ],
                vec![],
                None,
            ),
            s_if(
                e_binop(e_binop(e_binop(e_binop(e_var("option"), BinOp::StrictEq, e_str("session.serialize_handler")), BinOp::And, e_binop(e_var("value"), BinOp::StrictNotEq, e_str("php"))), BinOp::And, e_binop(e_var("value"), BinOp::StrictNotEq, e_str("php_serialize"))), BinOp::And, e_binop(e_var("value"), BinOp::StrictNotEq, e_str("php_binary"))),
                vec![
                    s_return(e_bool(false)),
                ],
                vec![],
                None,
            ),
            s_if(
                e_binop(e_binop(e_var("option"), BinOp::StrictEq, e_str("session.save_handler")), BinOp::And, e_binop(e_var("value"), BinOp::StrictNotEq, e_str("files"))),
                vec![
                    s_return(e_bool(false)),
                ],
                vec![],
                None,
            ),
            s_if(
                e_binop(e_binop(e_binop(e_binop(e_binop(e_var("option"), BinOp::StrictEq, e_str("session.cookie_samesite")), BinOp::And, e_binop(e_var("value"), BinOp::StrictNotEq, e_str(""))), BinOp::And, e_binop(e_call("strtolower", vec![e_cast(CastType::String, e_var("value"))]), BinOp::StrictNotEq, e_str("strict"))), BinOp::And, e_binop(e_call("strtolower", vec![e_cast(CastType::String, e_var("value"))]), BinOp::StrictNotEq, e_str("lax"))), BinOp::And, e_binop(e_call("strtolower", vec![e_cast(CastType::String, e_var("value"))]), BinOp::StrictNotEq, e_str("none"))),
                vec![
                    s_return(e_bool(false)),
                ],
                vec![],
                None,
            ),
            s_if(
                e_binop(e_binop(e_var("option"), BinOp::StrictEq, e_str("session.cookie_lifetime")), BinOp::And, e_binop(e_cast(CastType::Int, e_var("value")), BinOp::Lt, e_int(0))),
                vec![
                    s_return(e_bool(false)),
                ],
                vec![],
                None,
            ),
            s_if(
                e_binop(e_binop(e_binop(e_call("__elephc_php_version_id", vec![]), BinOp::GtEq, e_int(80400)), BinOp::And, e_binop(e_var("option"), BinOp::StrictEq, e_str("session.gc_probability"))), BinOp::And, e_binop(e_cast(CastType::Int, e_var("value")), BinOp::Lt, e_int(0))),
                vec![
                    s_expr(e_call("__elephc_web_trigger_error", vec![e_str("ini_set(): session.gc_probability must be greater than or equal to 0"), e_const("E_WARNING")])),
                    s_return(e_bool(false)),
                ],
                vec![],
                None,
            ),
            s_if(
                e_binop(e_binop(e_binop(e_call("__elephc_php_version_id", vec![]), BinOp::GtEq, e_int(80400)), BinOp::And, e_binop(e_var("option"), BinOp::StrictEq, e_str("session.gc_divisor"))), BinOp::And, e_binop(e_cast(CastType::Int, e_var("value")), BinOp::LtEq, e_int(0))),
                vec![
                    s_expr(e_call("__elephc_web_trigger_error", vec![e_str("ini_set(): session.gc_divisor must be greater than 0"), e_const("E_WARNING")])),
                    s_return(e_bool(false)),
                ],
                vec![],
                None,
            ),
            s_assign("old", e_call("__elephc_ini_get_raw", vec![e_var("option")])),
            s_if(
                e_binop(e_call("__elephc_php_version_id", vec![]), BinOp::GtEq, e_int(80400)),
                vec![
                    s_if(
                        e_binop(e_binop(e_var("option"), BinOp::StrictEq, e_str("session.sid_length")), BinOp::And, e_binop(e_cast(CastType::Int, e_var("value")), BinOp::StrictNotEq, e_int(32))),
                        vec![
                            s_expr(e_call("__elephc_web_trigger_error", vec![e_str("ini_set(): session.sid_length INI setting is deprecated"), e_const("E_DEPRECATED")])),
                        ],
                        vec![],
                        None,
                    ),
                    s_if(
                        e_binop(e_binop(e_var("option"), BinOp::StrictEq, e_str("session.sid_bits_per_character")), BinOp::And, e_binop(e_cast(CastType::Int, e_var("value")), BinOp::StrictNotEq, e_int(4))),
                        vec![
                            s_expr(e_call("__elephc_web_trigger_error", vec![e_str("ini_set(): session.sid_bits_per_character INI setting is deprecated"), e_const("E_DEPRECATED")])),
                        ],
                        vec![],
                        None,
                    ),
                    s_if(
                        e_binop(e_binop(e_var("option"), BinOp::StrictEq, e_str("session.use_only_cookies")), BinOp::And, e_binop(e_call("__elephc_session_ini_bool", vec![e_var("value")]), BinOp::StrictEq, e_int(0))),
                        vec![
                            s_expr(e_call("__elephc_web_trigger_error", vec![e_str("ini_set(): Disabling session.use_only_cookies INI setting is deprecated"), e_const("E_DEPRECATED")])),
                        ],
                        vec![],
                        None,
                    ),
                    s_if(
                        e_binop(e_binop(e_var("option"), BinOp::StrictEq, e_str("session.use_trans_sid")), BinOp::And, e_binop(e_call("__elephc_session_ini_bool", vec![e_var("value")]), BinOp::StrictEq, e_int(1))),
                        vec![
                            s_expr(e_call("__elephc_web_trigger_error", vec![e_str("ini_set(): Enabling session.use_trans_sid INI setting is deprecated"), e_const("E_DEPRECATED")])),
                        ],
                        vec![],
                        None,
                    ),
                    s_if(
                        e_binop(e_binop(e_var("option"), BinOp::StrictEq, e_str("session.referer_check")), BinOp::And, e_binop(e_cast(CastType::String, e_var("value")), BinOp::StrictNotEq, e_str(""))),
                        vec![
                            s_expr(e_call("__elephc_web_trigger_error", vec![e_str("ini_set(): Usage of session.referer_check INI setting is deprecated"), e_const("E_DEPRECATED")])),
                        ],
                        vec![],
                        None,
                    ),
                    s_if(
                        e_binop(e_binop(e_var("option"), BinOp::StrictEq, e_str("session.trans_sid_tags")), BinOp::And, e_binop(e_cast(CastType::String, e_var("value")), BinOp::StrictNotEq, e_str("a=href,area=href,frame=src,form="))),
                        vec![
                            s_expr(e_call("__elephc_web_trigger_error", vec![e_str("ini_set(): Usage of session.trans_sid_tags INI setting is deprecated"), e_const("E_DEPRECATED")])),
                        ],
                        vec![],
                        None,
                    ),
                    s_if(
                        e_binop(e_binop(e_var("option"), BinOp::StrictEq, e_str("session.trans_sid_hosts")), BinOp::And, e_binop(e_cast(CastType::String, e_var("value")), BinOp::StrictNotEq, e_str(""))),
                        vec![
                            s_expr(e_call("__elephc_web_trigger_error", vec![e_str("ini_set(): Usage of session.trans_sid_hosts INI setting is deprecated"), e_const("E_DEPRECATED")])),
                        ],
                        vec![],
                        None,
                    ),
                ],
                vec![],
                None,
            ),
            s_if(
                e_binop(e_var("option"), BinOp::StrictEq, e_str("session.name")),
                vec![
                    s_expr(e_call("elephc_web_session_set_name", vec![e_cast(CastType::String, e_var("value"))])),
                ],
                vec![],
                None,
            ),
            s_if(
                e_binop(e_var("option"), BinOp::StrictEq, e_str("session.save_path")),
                vec![
                    s_expr(e_call("elephc_web_session_set_save_path", vec![e_cast(CastType::String, e_var("value"))])),
                ],
                vec![],
                None,
            ),
            s_if(
                e_binop(e_var("option"), BinOp::StrictEq, e_str("session.save_handler")),
                vec![
                    s_static_prop_assign("__ElephcSessionState", "handler", e_null()),
                ],
                vec![],
                None,
            ),
            s_if(
                e_binop(e_var("option"), BinOp::StrictEq, e_str("session.cache_limiter")),
                vec![
                    s_expr(e_call("elephc_web_session_set_cache_limiter", vec![e_cast(CastType::String, e_var("value"))])),
                ],
                vec![],
                None,
            ),
            s_if(
                e_binop(e_var("option"), BinOp::StrictEq, e_str("session.cookie_samesite")),
                vec![
                    s_expr(e_call("elephc_web_session_set_cookie_params", vec![e_call("elephc_web_session_get_cookie_lifetime", vec![]), e_call("elephc_web_session_get_cookie_path", vec![]), e_call("elephc_web_session_get_cookie_domain", vec![]), e_call("elephc_web_session_get_cookie_secure", vec![]), e_call("elephc_web_session_get_cookie_partitioned", vec![]), e_call("elephc_web_session_get_cookie_httponly", vec![]), e_cast(CastType::String, e_var("value"))])),
                ],
                vec![],
                None,
            ),
            s_if(
                e_binop(e_var("option"), BinOp::StrictEq, e_str("session.cookie_path")),
                vec![
                    s_expr(e_call("elephc_web_session_set_cookie_params", vec![e_call("elephc_web_session_get_cookie_lifetime", vec![]), e_cast(CastType::String, e_var("value")), e_call("elephc_web_session_get_cookie_domain", vec![]), e_call("elephc_web_session_get_cookie_secure", vec![]), e_call("elephc_web_session_get_cookie_partitioned", vec![]), e_call("elephc_web_session_get_cookie_httponly", vec![]), e_call("elephc_web_session_get_cookie_samesite", vec![])])),
                ],
                vec![],
                None,
            ),
            s_if(
                e_binop(e_var("option"), BinOp::StrictEq, e_str("session.cookie_domain")),
                vec![
                    s_expr(e_call("elephc_web_session_set_cookie_params", vec![e_call("elephc_web_session_get_cookie_lifetime", vec![]), e_call("elephc_web_session_get_cookie_path", vec![]), e_cast(CastType::String, e_var("value")), e_call("elephc_web_session_get_cookie_secure", vec![]), e_call("elephc_web_session_get_cookie_partitioned", vec![]), e_call("elephc_web_session_get_cookie_httponly", vec![]), e_call("elephc_web_session_get_cookie_samesite", vec![])])),
                ],
                vec![],
                None,
            ),
            s_if(
                e_binop(e_var("option"), BinOp::StrictEq, e_str("session.cookie_lifetime")),
                vec![
                    s_expr(e_call("elephc_web_session_set_cookie_params", vec![e_cast(CastType::Int, e_var("value")), e_call("elephc_web_session_get_cookie_path", vec![]), e_call("elephc_web_session_get_cookie_domain", vec![]), e_call("elephc_web_session_get_cookie_secure", vec![]), e_call("elephc_web_session_get_cookie_partitioned", vec![]), e_call("elephc_web_session_get_cookie_httponly", vec![]), e_call("elephc_web_session_get_cookie_samesite", vec![])])),
                ],
                vec![],
                None,
            ),
            s_if(
                e_binop(e_var("option"), BinOp::StrictEq, e_str("session.cookie_secure")),
                vec![
                    s_expr(e_call("elephc_web_session_set_cookie_params", vec![e_call("elephc_web_session_get_cookie_lifetime", vec![]), e_call("elephc_web_session_get_cookie_path", vec![]), e_call("elephc_web_session_get_cookie_domain", vec![]), e_call("__elephc_session_ini_bool", vec![e_var("value")]), e_call("elephc_web_session_get_cookie_partitioned", vec![]), e_call("elephc_web_session_get_cookie_httponly", vec![]), e_call("elephc_web_session_get_cookie_samesite", vec![])])),
                ],
                vec![],
                None,
            ),
            s_if(
                e_binop(e_var("option"), BinOp::StrictEq, e_str("session.cookie_partitioned")),
                vec![
                    s_expr(e_call("elephc_web_session_set_cookie_params", vec![e_call("elephc_web_session_get_cookie_lifetime", vec![]), e_call("elephc_web_session_get_cookie_path", vec![]), e_call("elephc_web_session_get_cookie_domain", vec![]), e_call("elephc_web_session_get_cookie_secure", vec![]), e_call("__elephc_session_ini_bool", vec![e_var("value")]), e_call("elephc_web_session_get_cookie_httponly", vec![]), e_call("elephc_web_session_get_cookie_samesite", vec![])])),
                ],
                vec![],
                None,
            ),
            s_if(
                e_binop(e_var("option"), BinOp::StrictEq, e_str("session.cookie_httponly")),
                vec![
                    s_expr(e_call("elephc_web_session_set_cookie_params", vec![e_call("elephc_web_session_get_cookie_lifetime", vec![]), e_call("elephc_web_session_get_cookie_path", vec![]), e_call("elephc_web_session_get_cookie_domain", vec![]), e_call("elephc_web_session_get_cookie_secure", vec![]), e_call("elephc_web_session_get_cookie_partitioned", vec![]), e_call("__elephc_session_ini_bool", vec![e_var("value")]), e_call("elephc_web_session_get_cookie_samesite", vec![])])),
                ],
                vec![],
                None,
            ),
            s_if(
                e_binop(e_var("option"), BinOp::StrictEq, e_str("session.serialize_handler")),
                vec![
                    s_expr(e_call("elephc_web_session_set_serialize_handler", vec![e_cast(CastType::String, e_var("value"))])),
                ],
                vec![],
                None,
            ),
            s_if(
                e_binop(e_var("option"), BinOp::StrictEq, e_str("session.referer_check")),
                vec![
                    s_expr(e_call("elephc_web_session_set_referer_check", vec![e_cast(CastType::String, e_var("value"))])),
                ],
                vec![],
                None,
            ),
            s_if(
                e_binop(e_var("option"), BinOp::StrictEq, e_str("session.trans_sid_tags")),
                vec![
                    s_expr(e_call("elephc_web_session_set_trans_sid_tags", vec![e_cast(CastType::String, e_var("value"))])),
                ],
                vec![],
                None,
            ),
            s_if(
                e_binop(e_var("option"), BinOp::StrictEq, e_str("session.trans_sid_hosts")),
                vec![
                    s_expr(e_call("elephc_web_session_set_trans_sid_hosts", vec![e_cast(CastType::String, e_var("value"))])),
                ],
                vec![],
                None,
            ),
            s_if(
                e_binop(e_var("option"), BinOp::StrictEq, e_str("session.upload_progress.prefix")),
                vec![
                    s_expr(e_call("elephc_web_session_set_upload_progress_prefix", vec![e_cast(CastType::String, e_var("value"))])),
                ],
                vec![],
                None,
            ),
            s_if(
                e_binop(e_var("option"), BinOp::StrictEq, e_str("session.upload_progress.name")),
                vec![
                    s_expr(e_call("elephc_web_session_set_upload_progress_name", vec![e_cast(CastType::String, e_var("value"))])),
                ],
                vec![],
                None,
            ),
            s_if(
                e_binop(e_var("option"), BinOp::StrictEq, e_str("session.upload_progress.freq")),
                vec![
                    s_expr(e_call("elephc_web_session_set_upload_progress_freq", vec![e_cast(CastType::String, e_var("value"))])),
                ],
                vec![],
                None,
            ),
            s_if(
                e_binop(e_var("option"), BinOp::StrictEq, e_str("session.upload_progress.min_freq")),
                vec![
                    s_expr(e_call("elephc_web_session_set_upload_progress_min_freq", vec![e_cast(CastType::String, e_var("value"))])),
                ],
                vec![],
                None,
            ),
            s_if(
                e_binop(e_var("option"), BinOp::StrictEq, e_str("session.cache_expire")),
                vec![
                    s_expr(e_call("elephc_web_session_set_cache_expire", vec![e_cast(CastType::Int, e_var("value"))])),
                ],
                vec![],
                None,
            ),
            s_if(
                e_binop(e_var("option"), BinOp::StrictEq, e_str("session.gc_probability")),
                vec![
                    s_expr(e_call("elephc_web_session_set_gc_probability", vec![e_cast(CastType::Int, e_var("value"))])),
                ],
                vec![],
                None,
            ),
            s_if(
                e_binop(e_var("option"), BinOp::StrictEq, e_str("session.gc_divisor")),
                vec![
                    s_expr(e_call("elephc_web_session_set_gc_divisor", vec![e_cast(CastType::Int, e_var("value"))])),
                ],
                vec![],
                None,
            ),
            s_if(
                e_binop(e_var("option"), BinOp::StrictEq, e_str("session.gc_maxlifetime")),
                vec![
                    s_expr(e_call("elephc_web_session_set_gc_maxlifetime", vec![e_cast(CastType::Int, e_var("value"))])),
                ],
                vec![],
                None,
            ),
            s_if(
                e_binop(e_binop(e_var("option"), BinOp::StrictEq, e_str("session.sid_length")), BinOp::And, e_binop(e_call("elephc_web_session_set_sid_length", vec![e_cast(CastType::Int, e_var("value"))]), BinOp::StrictNotEq, e_int(1))),
                vec![
                    s_return(e_bool(false)),
                ],
                vec![],
                None,
            ),
            s_if(
                e_binop(e_binop(e_var("option"), BinOp::StrictEq, e_str("session.sid_bits_per_character")), BinOp::And, e_binop(e_call("elephc_web_session_set_sid_bits_per_character", vec![e_cast(CastType::Int, e_var("value"))]), BinOp::StrictNotEq, e_int(1))),
                vec![
                    s_return(e_bool(false)),
                ],
                vec![],
                None,
            ),
            s_if(
                e_binop(e_var("option"), BinOp::StrictEq, e_str("session.use_strict_mode")),
                vec![
                    s_expr(e_call("elephc_web_session_set_strict_mode", vec![e_call("__elephc_session_ini_bool", vec![e_var("value")])])),
                ],
                vec![],
                None,
            ),
            s_if(
                e_binop(e_var("option"), BinOp::StrictEq, e_str("session.use_cookies")),
                vec![
                    s_expr(e_call("elephc_web_session_set_use_cookies", vec![e_call("__elephc_session_ini_bool", vec![e_var("value")])])),
                ],
                vec![],
                None,
            ),
            s_if(
                e_binop(e_var("option"), BinOp::StrictEq, e_str("session.use_only_cookies")),
                vec![
                    s_expr(e_call("elephc_web_session_set_use_only_cookies", vec![e_call("__elephc_session_ini_bool", vec![e_var("value")])])),
                ],
                vec![],
                None,
            ),
            s_if(
                e_binop(e_var("option"), BinOp::StrictEq, e_str("session.lazy_write")),
                vec![
                    s_expr(e_call("elephc_web_session_set_lazy_write", vec![e_call("__elephc_session_ini_bool", vec![e_var("value")])])),
                ],
                vec![],
                None,
            ),
            s_if(
                e_binop(e_var("option"), BinOp::StrictEq, e_str("session.use_trans_sid")),
                vec![
                    s_expr(e_call("elephc_web_session_set_use_trans_sid", vec![e_call("__elephc_session_ini_bool", vec![e_var("value")])])),
                ],
                vec![],
                None,
            ),
            s_expr(e_call("__elephc_session_remember_bool_text", vec![e_var("option"), e_var("value")])),
            s_return(e_var("old")),
    ]);
    function("ini_set")
        .param("option", TypeExpr::Str)
        .param(
            "value",
            t_union(vec![
                TypeExpr::Str,
                TypeExpr::Int,
                TypeExpr::Float,
                TypeExpr::Bool,
                TypeExpr::Void,
            ]),
        )
        .returns(t_union(vec![TypeExpr::Str, TypeExpr::False]))
        .body(body)
        .build()
}

/// `__elephc_ini_session_details` — transcribed from the PHP form.
fn decl_fn_elephc_ini_session_details() -> Stmt {
    function("__elephc_ini_session_details")
        .returns(t_array())
        .body(vec![
            s_assign("__elephc_all", e_array(vec![])),
            s_foreach(e_call("__elephc_ini_session_keys", vec![]), None, "__elephc_ak", vec![
                s_assign("__elephc_av", e_call("__elephc_ini_session_detail_value", vec![e_var("__elephc_ak")])),
                s_assign("__elephc_access", e_ternary(e_call("__elephc_session_ini_perdir", vec![e_var("__elephc_ak")]), e_int(2), e_int(7))),
                s_array_assign("__elephc_all", e_var("__elephc_ak"), e_array_assoc(vec![(e_str("global_value"), e_var("__elephc_av")), (e_str("local_value"), e_var("__elephc_av")), (e_str("access"), e_var("__elephc_access"))])),
            ]),
            s_return(e_var("__elephc_all")),
        ])
        .build()
}

/// `__elephc_ini_session_detail_value` — transcribed from the PHP form.
fn decl_fn_elephc_ini_session_detail_value() -> Stmt {
    function("__elephc_ini_session_detail_value")
        .param("option", TypeExpr::Str)
        .returns(t_nullable(TypeExpr::Str))
        .body(vec![
            s_if(
                e_binop(e_var("option"), BinOp::StrictEq, e_str("")),
                vec![
                    s_return(e_null()),
                ],
                vec![],
                None,
            ),
            s_assign("__elephc_sv", e_call("__elephc_ini_get_raw", vec![e_var("option")])),
            s_return(e_var("__elephc_sv")),
        ])
        .build()
}

/// `__elephc_ini_opcache_details` — transcribed from the PHP form.
fn decl_fn_elephc_ini_opcache_details() -> Stmt {
    function("__elephc_ini_opcache_details")
        .returns(t_array())
        .body(vec![
            s_assign("__elephc_all", e_array(vec![])),
            s_foreach(e_call("__elephc_opcache_ini_keys", vec![]), None, "__elephc_ok", vec![
                s_assign("__elephc_ov", e_call("__elephc_opcache_ini_detail_value", vec![e_var("__elephc_ok")])),
                s_array_assign("__elephc_all", e_var("__elephc_ok"), e_array_assoc(vec![(e_str("global_value"), e_var("__elephc_ov")), (e_str("local_value"), e_var("__elephc_ov")), (e_str("access"), e_call("__elephc_opcache_ini_access", vec![e_var("__elephc_ok")]))])),
            ]),
            s_return(e_var("__elephc_all")),
        ])
        .build()
}

/// `__elephc_ini_combined_details` — transcribed from the PHP form.
fn decl_fn_elephc_ini_combined_details() -> Stmt {
    function("__elephc_ini_combined_details")
        .returns(t_array())
        .body(vec![
            s_assign("__elephc_all", e_array(vec![])),
            s_foreach(e_call("__elephc_ini_session_keys", vec![]), None, "__elephc_ak", vec![
                s_assign("__elephc_av", e_call("__elephc_ini_session_detail_value", vec![e_var("__elephc_ak")])),
                s_assign("__elephc_access", e_ternary(e_call("__elephc_session_ini_perdir", vec![e_var("__elephc_ak")]), e_int(2), e_int(7))),
                s_array_assign("__elephc_all", e_var("__elephc_ak"), e_array_assoc(vec![(e_str("global_value"), e_var("__elephc_av")), (e_str("local_value"), e_var("__elephc_av")), (e_str("access"), e_var("__elephc_access"))])),
            ]),
            s_foreach(e_call("__elephc_opcache_ini_keys", vec![]), None, "__elephc_ok", vec![
                s_assign("__elephc_ov", e_call("__elephc_opcache_ini_detail_value", vec![e_var("__elephc_ok")])),
                s_array_assign("__elephc_all", e_var("__elephc_ok"), e_array_assoc(vec![(e_str("global_value"), e_var("__elephc_ov")), (e_str("local_value"), e_var("__elephc_ov")), (e_str("access"), e_call("__elephc_opcache_ini_access", vec![e_var("__elephc_ok")]))])),
            ]),
            s_return(e_var("__elephc_all")),
        ])
        .build()
}

/// `__elephc_ini_session_plain` — transcribed from the PHP form.
fn decl_fn_elephc_ini_session_plain() -> Stmt {
    function("__elephc_ini_session_plain")
        .returns(t_array())
        .body(vec![
            s_assign("__elephc_all", e_array(vec![])),
            s_foreach(e_call("__elephc_ini_session_keys", vec![]), None, "__elephc_ak", vec![
                s_array_assign("__elephc_all", e_var("__elephc_ak"), e_call("__elephc_ini_session_detail_value", vec![e_var("__elephc_ak")])),
            ]),
            s_return(e_var("__elephc_all")),
        ])
        .build()
}

/// `__elephc_ini_opcache_plain` — transcribed from the PHP form.
fn decl_fn_elephc_ini_opcache_plain() -> Stmt {
    function("__elephc_ini_opcache_plain")
        .returns(t_array())
        .body(vec![
            s_assign("__elephc_all", e_array(vec![])),
            s_foreach(e_call("__elephc_opcache_ini_keys", vec![]), None, "__elephc_ok", vec![
                s_array_assign("__elephc_all", e_var("__elephc_ok"), e_call("__elephc_opcache_ini_detail_value", vec![e_var("__elephc_ok")])),
            ]),
            s_return(e_var("__elephc_all")),
        ])
        .build()
}

/// `__elephc_ini_combined_plain` — transcribed from the PHP form.
fn decl_fn_elephc_ini_combined_plain() -> Stmt {
    function("__elephc_ini_combined_plain")
        .returns(t_array())
        .body(vec![
            s_assign("__elephc_all", e_array(vec![])),
            s_foreach(e_call("__elephc_ini_session_keys", vec![]), None, "__elephc_ak", vec![
                s_array_assign("__elephc_all", e_var("__elephc_ak"), e_call("__elephc_ini_session_detail_value", vec![e_var("__elephc_ak")])),
            ]),
            s_foreach(e_call("__elephc_opcache_ini_keys", vec![]), None, "__elephc_ok", vec![
                s_array_assign("__elephc_all", e_var("__elephc_ok"), e_call("__elephc_opcache_ini_detail_value", vec![e_var("__elephc_ok")])),
            ]),
            s_return(e_var("__elephc_all")),
        ])
        .build()
}

/// `__elephc_ini_all_details` — transcribed from the PHP form.
fn decl_fn_elephc_ini_all_details() -> Stmt {
    function("__elephc_ini_all_details")
        .param_default("extension", t_nullable(TypeExpr::Str), e_null())
        .returns(t_array())
        .body(vec![
            s_if(
                e_binop(e_var("extension"), BinOp::StrictEq, e_str("session")),
                vec![
                    s_return(e_call("__elephc_ini_session_details", vec![])),
                ],
                vec![],
                None,
            ),
            s_if(
                e_binop(e_var("extension"), BinOp::StrictEq, e_str("zend opcache")),
                vec![
                    s_return(e_call("__elephc_ini_opcache_details", vec![])),
                ],
                vec![],
                None,
            ),
            s_return(e_call("__elephc_ini_combined_details", vec![])),
        ])
        .build()
}

/// `__elephc_ini_all_plain` — transcribed from the PHP form.
fn decl_fn_elephc_ini_all_plain() -> Stmt {
    function("__elephc_ini_all_plain")
        .param_default("extension", t_nullable(TypeExpr::Str), e_null())
        .returns(t_array())
        .body(vec![
            s_if(
                e_binop(e_var("extension"), BinOp::StrictEq, e_str("session")),
                vec![
                    s_return(e_call("__elephc_ini_session_plain", vec![])),
                ],
                vec![],
                None,
            ),
            s_if(
                e_binop(e_var("extension"), BinOp::StrictEq, e_str("zend opcache")),
                vec![
                    s_return(e_call("__elephc_ini_opcache_plain", vec![])),
                ],
                vec![],
                None,
            ),
            s_return(e_call("__elephc_ini_combined_plain", vec![])),
        ])
        .build()
}

/// `ini_get_all` — transcribed from the PHP form.
fn decl_fn_ini_get_all() -> Stmt {
    crate::shared_ini_prelude::all_declaration(true)
}

/// `bootstrap 39` — transcribed from the PHP form.
fn decl_stmt_bootstrap_39() -> Stmt {
    s_static_prop_assign("__ElephcSessionState", "handler", e_null())
}

/// `bootstrap 40` — transcribed from the PHP form.
fn decl_stmt_bootstrap_40() -> Stmt {
    s_static_prop_assign("__ElephcSessionState", "shutdown", e_bool(true))
}

/// `bootstrap 41` — transcribed from the PHP form.
fn decl_stmt_bootstrap_41() -> Stmt {
    s_static_prop_assign("__ElephcSessionState", "snapshot", e_str(""))
}

/// `bootstrap 42` — transcribed from the PHP form.
fn decl_stmt_bootstrap_42() -> Stmt {
    s_static_prop_assign("__ElephcSessionState", "snapshotValid", e_bool(false))
}

/// `bootstrap 43` — transcribed from the PHP form.
fn decl_stmt_bootstrap_43() -> Stmt {
    s_static_prop_assign("__ElephcSessionState", "sendCookie", e_bool(false))
}

/// `bootstrap 43a` — `__elephc_shutdown_function_state(null, [], 3);`, transcribed from the PHP
/// form.
///
/// A PER-REQUEST RESET, not initialization. The registry is a STATIC function local, so it
/// outlives the request that filled it: a reused worker would otherwise re-run the previous
/// request's shutdown callbacks. Lettered rather than renumbered for the reason `bootstrap 6a`
/// is — it must sit after the `__ElephcSessionState` resets and BEFORE the `session.auto_start`
/// check, because that check can run user code.
fn decl_stmt_bootstrap_43a() -> Stmt {
    s_expr(e_call("__elephc_shutdown_function_state", vec![e_null(), e_array(vec![]), e_int(3)]))
}

/// `bootstrap 43c` — `__elephc_last_error_int(2);`, the same per-request reset for
/// `error_get_last()`'s native record.
///
/// php starts every request with no last error: a fresh php-fpm or `php -S` request answers
/// `error_get_last()` with `null` however many diagnostics the PREVIOUS request raised.
///
/// The record is native process storage, and every request is served by a FORKED HANDLER CHILD
/// (`elephc-web/src/isolated_worker.rs`), so a child already starts from whatever the parent
/// held -- which is a record the parent wrote before forking, if any diagnostic fired while it
/// booted. Clearing at the head of the request makes the record request-scoped whatever the
/// isolation mode, beside `43a` and `43b`; what else crosses a boundary is listed under
/// `REQUEST_SCOPED_RUNTIME_FLAGS` and `__elephc_eval_include_request_reset`.
///
/// Field 2 clears: the reader then returns `null` exactly as a first-ever call does.
fn decl_stmt_bootstrap_43c() -> Stmt {
    s_expr(e_call("__elephc_last_error_int", vec![e_int(2)]))
}

/// `bootstrap 44` — transcribed from the PHP form.
fn decl_stmt_bootstrap_44() -> Stmt {
    s_if(
        e_binop(e_call("elephc_web_session_get_auto_start", vec![]), BinOp::StrictEq, e_int(1)),
        vec![
            s_expr(e_call("__elephc_session_start_core", vec![e_int(0)])),
        ],
        vec![],
        None,
    )
}

/// Builds the complete web surface for declaration audits and prelude tooling.
#[cfg(test)]
pub(crate) fn web_declarations(
    php_version: PhpVersion,
    ini_overrides: &[(String, String)],
    needs: super::SuperglobalNeeds,
) -> Program {
    web_declarations_with_environment(php_version, ini_overrides, needs.env, needs.request)
}

/// Builds the web surface, copying the environment and merging `$_REQUEST` only
/// when user code can observe them. The empty `$_ENV` array remains available for
/// internal session callback storage in either case.
pub(crate) fn web_declarations_with_environment(
    php_version: PhpVersion,
    ini_overrides: &[(String, String)],
    populate_environment: bool,
    populate_request: bool,
) -> Program {
    internal_declarations(|| {
        let mut declarations: Program = vec![
            decl_extern_elephc_web_method(),
            decl_extern_elephc_web_uri(),
            decl_extern_elephc_web_path(),
            decl_extern_elephc_web_query_string(),
            decl_extern_elephc_web_header_count(),
            decl_extern_elephc_web_header_name(),
            decl_extern_elephc_web_header_value(),
            decl_extern_elephc_web_body_ptr(),
            decl_extern_elephc_web_body_len(),
            decl_extern_elephc_web_remote_addr(),
            decl_extern_elephc_web_remote_port(),
            decl_extern_elephc_web_request_scheme(),
            decl_extern_elephc_web_is_https(),
            decl_extern_elephc_web_server_addr(),
            decl_extern_elephc_web_server_port(),
            decl_extern_elephc_web_protocol(),
            decl_extern_elephc_web_request_time(),
            decl_extern_elephc_web_handle_uncaught_exception(),
            decl_extern_elephc_web_env_count(),
            decl_extern_elephc_web_env_name(),
            decl_extern_elephc_web_env_value(),
            decl_extern_elephc_web_multipart_query(),
            decl_extern_elephc_web_input_limits(),
            decl_extern_elephc_web_cookie_query(),
            decl_extern_elephc_web_input_exceeded(),
            decl_extern_elephc_web_input_nesting(),
            decl_extern_elephc_web_files_json(),
        decl_extern_elephc_web_files_depth(),
            decl_extern_elephc_web_session_reset(),
            decl_extern_elephc_web_session_get_name(),
            decl_extern_elephc_web_session_set_name(),
            decl_extern_elephc_web_remove_cookie(),
            decl_extern_elephc_web_session_get_id(),
            decl_extern_elephc_web_session_set_id(),
            decl_extern_elephc_web_session_clear_id(),
            decl_extern_elephc_web_session_get_status(),
            decl_extern_elephc_web_session_set_status(),
            decl_extern_elephc_web_session_get_save_path(),
            decl_extern_elephc_web_session_set_save_path(),
            decl_extern_elephc_web_session_get_cache_limiter(),
            decl_extern_elephc_web_session_set_cache_limiter(),
            decl_extern_elephc_web_session_get_cache_expire(),
            decl_extern_elephc_web_session_set_cache_expire(),
            decl_extern_elephc_web_session_get_cookie_lifetime(),
            decl_extern_elephc_web_session_get_cookie_path(),
            decl_extern_elephc_web_session_get_cookie_domain(),
            decl_extern_elephc_web_session_get_cookie_secure(),
            decl_extern_elephc_web_session_get_cookie_partitioned(),
            decl_extern_elephc_web_session_get_cookie_httponly(),
            decl_extern_elephc_web_session_get_cookie_samesite(),
            decl_extern_elephc_web_session_set_cookie_params(),
            decl_extern_elephc_web_session_data_stage(),
            decl_extern_elephc_web_session_data_len(),
            decl_extern_elephc_web_session_read_bytes(),
            decl_extern_elephc_web_session_last_read_ok(),
            decl_extern_elephc_web_session_write_bytes(),
            decl_extern_elephc_web_session_destroy(),
            decl_extern_elephc_web_session_abort(),
            decl_extern_elephc_web_session_create_id(),
            decl_extern_elephc_web_session_gc(),
            decl_extern_elephc_web_session_count_entries_bytes(),
            decl_extern_elephc_web_session_entry_key_bytes(),
            decl_extern_elephc_web_session_entry_value_bytes(),
            decl_extern_elephc_web_session_snapshot_bytes(),
            decl_extern_elephc_web_session_file_exists(),
            decl_extern_elephc_web_session_touch(),
            decl_extern_elephc_web_session_should_gc(),
            decl_extern_elephc_web_session_get_strict_mode(),
            decl_extern_elephc_web_session_set_strict_mode(),
            decl_extern_elephc_web_session_get_serialize_handler(),
            decl_extern_elephc_web_session_set_serialize_handler(),
            decl_extern_elephc_web_session_get_gc_probability(),
            decl_extern_elephc_web_session_set_gc_probability(),
            decl_extern_elephc_web_session_get_gc_divisor(),
            decl_extern_elephc_web_session_set_gc_divisor(),
            decl_extern_elephc_web_session_get_gc_maxlifetime(),
            decl_extern_elephc_web_session_set_gc_maxlifetime(),
            decl_extern_elephc_web_session_get_sid_length(),
            decl_extern_elephc_web_session_set_sid_length(),
            decl_extern_elephc_web_session_get_sid_bits_per_character(),
            decl_extern_elephc_web_session_set_sid_bits_per_character(),
            decl_extern_elephc_web_session_count_entries_bin_bytes(),
            decl_extern_elephc_web_session_entry_key_bin_bytes(),
            decl_extern_elephc_web_session_entry_value_bin_bytes(),
            decl_extern_elephc_web_session_get_referer_check(),
            decl_extern_elephc_web_session_set_referer_check(),
            decl_extern_elephc_web_session_get_use_only_cookies(),
            decl_extern_elephc_web_session_set_use_only_cookies(),
            decl_extern_elephc_web_session_get_use_cookies(),
            decl_extern_elephc_web_session_set_use_cookies(),
            decl_extern_elephc_web_session_get_lazy_write(),
            decl_extern_elephc_web_session_set_lazy_write(),
            decl_extern_elephc_web_session_get_use_trans_sid(),
            decl_extern_elephc_web_session_set_use_trans_sid(),
            decl_extern_elephc_web_session_get_trans_sid_tags(),
            decl_extern_elephc_web_session_set_trans_sid_tags(),
            decl_extern_elephc_web_session_get_trans_sid_hosts(),
            decl_extern_elephc_web_session_set_trans_sid_hosts(),
            decl_extern_elephc_web_session_get_upload_progress_enabled(),
            decl_extern_elephc_web_session_set_upload_progress_enabled(),
            decl_extern_elephc_web_session_get_upload_progress_cleanup(),
            decl_extern_elephc_web_session_set_upload_progress_cleanup(),
            decl_extern_elephc_web_session_get_upload_progress_prefix(),
            decl_extern_elephc_web_session_set_upload_progress_prefix(),
            decl_extern_elephc_web_session_get_upload_progress_name(),
            decl_extern_elephc_web_session_set_upload_progress_name(),
            decl_extern_elephc_web_session_get_upload_progress_freq(),
            decl_extern_elephc_web_session_set_upload_progress_freq(),
            decl_extern_elephc_web_session_get_upload_progress_min_freq(),
            decl_extern_elephc_web_session_set_upload_progress_min_freq(),
            decl_extern_elephc_web_session_get_auto_start(),
            decl_extern_elephc_web_session_set_auto_start(),
            decl_fn_elephc_php_version_id(php_version.version_id()),
            decl_stmt_bootstrap_1(),
            decl_stmt_bootstrap_2(),
            decl_stmt_bootstrap_3(),
            decl_stmt_bootstrap_4(),
            decl_stmt_bootstrap_5(),
            decl_stmt_bootstrap_6(),
            decl_stmt_bootstrap_6a(),
            decl_stmt_bootstrap_6b(),
            decl_stmt_bootstrap_6c(),
            decl_stmt_bootstrap_6d(),
            decl_stmt_bootstrap_7(),
            decl_stmt_bootstrap_8(),
            decl_stmt_bootstrap_9(),
            decl_stmt_bootstrap_10(),
            decl_stmt_bootstrap_11(),
            decl_stmt_bootstrap_12(),
            decl_stmt_bootstrap_13(),
            decl_stmt_bootstrap_14(),
            decl_stmt_bootstrap_15(),
            decl_stmt_bootstrap_15a(),
            decl_stmt_bootstrap_16(),
            decl_stmt_bootstrap_17(),
            decl_stmt_bootstrap_18(),
            decl_stmt_bootstrap_45(),
            decl_stmt_input_limits(),
            decl_stmt_input_nesting(),
            decl_stmt_bootstrap_19(),
            decl_stmt_bootstrap_20(),
            decl_stmt_bootstrap_21(),
            decl_stmt_bootstrap_22(),
            decl_stmt_bootstrap_23(),
            decl_stmt_bootstrap_24(),
            decl_stmt_bootstrap_25(),
            decl_stmt_bootstrap_26(),
            decl_stmt_bootstrap_27(),
            decl_stmt_bootstrap_28(),
            decl_stmt_bootstrap_29(),
            decl_stmt_bootstrap_30(populate_request),
            decl_stmt_bootstrap_31(populate_request),
            decl_stmt_bootstrap_32(populate_request),
            decl_stmt_bootstrap_33(),
        ];
        if populate_environment {
            declarations.extend([
                decl_stmt_bootstrap_34(),
                decl_stmt_bootstrap_35(),
            ]);
        }
        declarations.extend([
            decl_fn_elephc_emit_cookie(),
            decl_fn_setcookie(),
            decl_fn_setrawcookie(),
            decl_fn_request_parse_body(),
            decl_stmt_bootstrap_36(),
            decl_stmt_bootstrap_37(),
            decl_stmt_bootstrap_38(),
            decl_fn_elephc_session_stage_bytes(),
            decl_fn_elephc_session_copy_bytes(),
            decl_fn_elephc_session_read_file(),
            decl_fn_elephc_session_write_file(),
            decl_fn_elephc_session_snapshot_bytes(),
            decl_fn_elephc_session_entry_count(),
            decl_fn_elephc_session_entry_bytes(),
            decl_class_sessionhandler(),
            decl_class_elephcsessionstate(),
            decl_class_elephccallablesessionhandler(),
            // `decl_fn_error_log()` stood here, and `decl_fn_elephc_shutdown_function_state()` /
            // `decl_fn_register_shutdown_function()` right after it; all three are now among the
            // declarations `error_handling_prelude::declarations()` contributes further down.
            // Function declarations are hoisted, so moving them past the session helpers is a
            // change of reading order only.
            decl_fn_elephc_session_trigger_error(),
            decl_fn_elephc_session_start_option_known(),
            decl_fn_session_start(),
            decl_fn_elephc_session_start_core(),
            decl_fn_session_write_close(),
            decl_fn_session_destroy(),
            decl_fn_session_id(),
            decl_fn_session_name(),
            decl_fn_session_status(),
            decl_fn_session_unset(),
            decl_fn_session_encode(),
            decl_fn_session_decode(),
            decl_fn_session_save_path(),
            decl_fn_session_regenerate_id(),
            decl_fn_session_create_id(),
            decl_fn_session_gc(),
            decl_fn_session_abort(),
            decl_fn_session_reset(),
            decl_fn_session_cache_limiter(),
            decl_fn_session_cache_expire(),
            decl_fn_session_get_cookie_params(),
            decl_fn_session_set_cookie_params(),
            decl_fn_session_commit(),
            decl_fn_session_register_shutdown(),
            decl_fn_session_module_name(),
            decl_fn_session_set_save_handler(),
            decl_fn_elephc_session_encode(),
            decl_fn_elephc_session_decode(),
            decl_fn_elephc_session_send_cookie(),
            decl_fn_elephc_session_send_cache_headers(),
            decl_fn_elephc_ini_session_keys(),
            decl_fn_elephc_is_session_ini(),
            decl_fn_ini_restore(),
            decl_fn_elephc_ini_get_raw(),
            decl_fn_elephc_request_merge(),
        ]);

        // PHP's error/exception-handling surface — `error_reporting()`, the two handler
        // stacks, `trigger_error()` and the engine-diagnostic dispatch pair. It used to be
        // spelled out inline right after `error_log()` above, but it is not a `--web` surface:
        // every SAPI has it, and a plain CLI build had NONE of it (`Call to undefined function
        // error_reporting()`). The bodies moved to `crate::error_handling_prelude`, which the
        // non-`--web` path injects pay-for-use, and `--web` takes the SAME declarations from
        // there. Two copies of PHP's error rule would diverge; one hands out both surfaces.
        //
        // The order moved with it (from between `error_log` and the shutdown registry to here).
        // These twelve are all FUNCTION DECLARATIONS, which are hoisted — unlike the executable
        // `bootstrap N` statements interleaved further down, whose position IS semantics.
        declarations.extend(crate::error_handling_prelude::declarations());

        // The shared `opcache.*` INI helpers (`__elephc_opcache_ini_string` / `_access` / `_keys`
        // / `_all_details` / `_all_plain`), baked for the compile target so `ini_get`/`ini_set`/
        // `ini_get_all` can answer opcache directive queries ahead of the session dispatch. The
        // `_all_*` helpers are opcache-only and unreachable under `--web` (the combined
        // session+opcache all-helpers below own that job), so `prune_unreachable_prelude_functions`
        // drops them from a `--web` binary.
        //
        // The runtime `ELEPHC_INI_*` environment block goes in FIRST and only here on the `--web`
        // path: the raw-string arms above call into it, and so does the injected
        // `opcache_get_configuration()` (which `opcache_prelude::inject_if_used` emits BEFORE this
        // runs, so `prune_unreachable_prelude_functions` already sees those calls as roots).
        declarations.extend(opcache_prelude::env_override_declarations());
        declarations.extend(opcache_prelude::ini_helper_declarations(
            php_version,
            ini_overrides,
        ));
        declarations.extend(crate::shared_ini_prelude::memory_limit_state_decls(
            &crate::shared_ini_prelude::memory_limit_initial(ini_overrides),
        ));

        // `__elephc_ini_module_known($m)`: the KNOWN-MODULE predicate `ini_get_all`'s extension
        // filter uses to tell "known module with no INI directives" (`[]`) from "no such module"
        // (`E_WARNING` + `false`). Rendered from `opcache_prelude::cli_ini::INI_KNOWN_MODULES`,
        // lowercased, plus `'session'` (the extra module a `--web` binary registers). This is
        // deliberately NOT the `extension_loaded()` set: recognition survives partial function
        // coverage (`ini_get_all('ctype')` is `[]` in reference PHP), the loaded promise does not.
        declarations.push(opcache_prelude::ini_module_known_declaration(true));

        declarations.extend([
            decl_fn_ini_get(),
            decl_fn_elephc_session_ini_perdir(),
            decl_fn_elephc_session_ini_bool(),
            decl_fn_elephc_session_bool_text(),
            decl_fn_elephc_session_remember_bool_text(),
            decl_extern_session_bool_text_set(),
            decl_extern_session_bool_text_has(),
            decl_extern_session_bool_text_get(),
            decl_fn_elephc_session_name_valid(),
            decl_fn_ini_set(),
            decl_fn_elephc_ini_session_details(),
            decl_fn_elephc_ini_session_detail_value(),
            decl_fn_elephc_ini_opcache_details(),
            decl_fn_elephc_ini_combined_details(),
            decl_fn_elephc_ini_session_plain(),
            decl_fn_elephc_ini_opcache_plain(),
            decl_fn_elephc_ini_combined_plain(),
            decl_fn_elephc_ini_all_details(),
            decl_fn_elephc_ini_all_plain(),
            decl_fn_ini_get_all(),
            decl_stmt_bootstrap_39(),
            decl_stmt_bootstrap_40(),
            decl_stmt_bootstrap_41(),
            decl_stmt_bootstrap_42(),
            decl_stmt_bootstrap_43(),
            decl_stmt_bootstrap_43a(),
            decl_stmt_bootstrap_43c(),
            decl_stmt_bootstrap_44(),
        ]);

        // php opens the request with an output buffer when `output_buffering` is configured
        // (`php -d output_buffering=4096 -S`): the response head stays editable until that many
        // bytes were produced. The value comes from `--ini` at compile time or from the runtime
        // `ELEPHC_INI_output_buffering` environment variable (the runtime one wins).
        declarations.push(extern_fn("elephc_web_output_buffering", "elephc_web")
            .param("compiled", CType::Int)
            .returns(CType::Int)
            .build());
        declarations.push(crate::shared_ini_prelude::output_buffering_start_decl());
        declarations.push(s_expr(e_call(
            "__elephc_output_buffering_start",
            vec![e_int(crate::shared_ini_prelude::output_buffering_level(ini_overrides))],
        )));

        declarations
    })
}

/// Builds the same PHP-level session extension used by `--web`, with no HTTP globals or
/// executable request bootstraps. The functions share the existing session C ABI; a CLI
/// link pulls those referenced archive members without whole-archiving the web entrypoint.
pub(crate) fn session_declarations(
    php_version: PhpVersion,
    _ini_overrides: &[(String, String)],
) -> Program {
    internal_declarations(|| {
        let mut declarations: Program = vec![
            decl_extern_elephc_web_session_reset(),
            decl_extern_elephc_web_session_get_name(),
            decl_extern_elephc_web_session_set_name(),
            decl_extern_elephc_web_remove_cookie(),
            decl_extern_elephc_web_session_get_id(),
            decl_extern_elephc_web_session_set_id(),
            decl_extern_elephc_web_session_get_status(),
            decl_extern_elephc_web_session_set_status(),
            decl_extern_elephc_web_session_get_save_path(),
            decl_extern_elephc_web_session_set_save_path(),
            decl_extern_elephc_web_session_get_cache_limiter(),
            decl_extern_elephc_web_session_set_cache_limiter(),
            decl_extern_elephc_web_session_get_cache_expire(),
            decl_extern_elephc_web_session_set_cache_expire(),
            decl_extern_elephc_web_session_get_cookie_lifetime(),
            decl_extern_elephc_web_session_get_cookie_path(),
            decl_extern_elephc_web_session_get_cookie_domain(),
            decl_extern_elephc_web_session_get_cookie_secure(),
            decl_extern_elephc_web_session_get_cookie_partitioned(),
            decl_extern_elephc_web_session_get_cookie_httponly(),
            decl_extern_elephc_web_session_get_cookie_samesite(),
            decl_extern_elephc_web_session_set_cookie_params(),
            decl_extern_elephc_web_session_data_stage(),
            decl_extern_elephc_web_session_data_len(),
            decl_extern_elephc_web_session_read_bytes(),
            decl_extern_elephc_web_session_last_read_ok(),
            decl_extern_elephc_web_session_write_bytes(),
            decl_extern_elephc_web_session_destroy(),
            decl_extern_elephc_web_session_abort(),
            decl_extern_elephc_web_session_create_id(),
            decl_extern_elephc_web_session_gc(),
            decl_extern_elephc_web_session_count_entries_bytes(),
            decl_extern_elephc_web_session_entry_key_bytes(),
            decl_extern_elephc_web_session_entry_value_bytes(),
            decl_extern_elephc_web_session_snapshot_bytes(),
            decl_extern_elephc_web_session_file_exists(),
            decl_extern_elephc_web_session_touch(),
            decl_extern_elephc_web_session_should_gc(),
            decl_extern_elephc_web_session_get_strict_mode(),
            decl_extern_elephc_web_session_set_strict_mode(),
            decl_extern_elephc_web_session_get_serialize_handler(),
            decl_extern_elephc_web_session_set_serialize_handler(),
            decl_extern_elephc_web_session_get_gc_probability(),
            decl_extern_elephc_web_session_set_gc_probability(),
            decl_extern_elephc_web_session_get_gc_divisor(),
            decl_extern_elephc_web_session_set_gc_divisor(),
            decl_extern_elephc_web_session_get_gc_maxlifetime(),
            decl_extern_elephc_web_session_set_gc_maxlifetime(),
            decl_extern_elephc_web_session_get_sid_length(),
            decl_extern_elephc_web_session_set_sid_length(),
            decl_extern_elephc_web_session_get_sid_bits_per_character(),
            decl_extern_elephc_web_session_set_sid_bits_per_character(),
            decl_extern_elephc_web_session_count_entries_bin_bytes(),
            decl_extern_elephc_web_session_entry_key_bin_bytes(),
            decl_extern_elephc_web_session_entry_value_bin_bytes(),
            decl_extern_elephc_web_session_get_referer_check(),
            decl_extern_elephc_web_session_set_referer_check(),
            decl_extern_elephc_web_session_get_use_only_cookies(),
            decl_extern_elephc_web_session_set_use_only_cookies(),
            decl_extern_elephc_web_session_get_use_cookies(),
            decl_extern_elephc_web_session_set_use_cookies(),
            decl_extern_elephc_web_session_get_lazy_write(),
            decl_extern_elephc_web_session_set_lazy_write(),
            decl_extern_elephc_web_session_get_use_trans_sid(),
            decl_extern_elephc_web_session_set_use_trans_sid(),
            decl_extern_elephc_web_session_get_trans_sid_tags(),
            decl_extern_elephc_web_session_set_trans_sid_tags(),
            decl_extern_elephc_web_session_get_trans_sid_hosts(),
            decl_extern_elephc_web_session_set_trans_sid_hosts(),
            decl_extern_elephc_web_session_get_upload_progress_enabled(),
            decl_extern_elephc_web_session_set_upload_progress_enabled(),
            decl_extern_elephc_web_session_get_upload_progress_cleanup(),
            decl_extern_elephc_web_session_set_upload_progress_cleanup(),
            decl_extern_elephc_web_session_get_upload_progress_prefix(),
            decl_extern_elephc_web_session_set_upload_progress_prefix(),
            decl_extern_elephc_web_session_get_upload_progress_name(),
            decl_extern_elephc_web_session_set_upload_progress_name(),
            decl_extern_elephc_web_session_get_upload_progress_freq(),
            decl_extern_elephc_web_session_set_upload_progress_freq(),
            decl_extern_elephc_web_session_get_upload_progress_min_freq(),
            decl_extern_elephc_web_session_set_upload_progress_min_freq(),
            decl_extern_elephc_web_session_get_auto_start(),
            decl_extern_elephc_web_session_set_auto_start(),
            decl_fn_elephc_php_version_id(php_version.version_id()),
            decl_fn_elephc_emit_cookie(),
            decl_fn_setcookie(),
            decl_fn_setrawcookie(),
            decl_stmt_bootstrap_36(),
            decl_stmt_bootstrap_37(),
            decl_stmt_bootstrap_38(),
            decl_fn_elephc_session_stage_bytes(),
            decl_fn_elephc_session_copy_bytes(),
            decl_fn_elephc_session_read_file(),
            decl_fn_elephc_session_write_file(),
            decl_fn_elephc_session_snapshot_bytes(),
            decl_fn_elephc_session_entry_count(),
            decl_fn_elephc_session_entry_bytes(),
            decl_class_sessionhandler(),
            decl_class_elephcsessionstate(),
            decl_class_elephccallablesessionhandler(),
            decl_fn_elephc_session_trigger_error(),
            decl_fn_elephc_session_start_option_known(),
            decl_fn_session_start(),
            decl_fn_elephc_session_start_core(),
            decl_fn_session_write_close(),
            decl_fn_session_destroy(),
            decl_fn_session_id(),
            decl_fn_session_name(),
            decl_fn_session_status(),
            decl_fn_session_unset(),
            decl_fn_session_encode(),
            decl_fn_session_decode(),
            decl_fn_session_save_path(),
            decl_fn_session_regenerate_id(),
            decl_fn_session_create_id(),
            decl_fn_session_gc(),
            decl_fn_session_abort(),
            decl_fn_session_reset(),
            decl_fn_session_cache_limiter(),
            decl_fn_session_cache_expire(),
            decl_fn_session_get_cookie_params(),
            decl_fn_session_set_cookie_params(),
            decl_fn_session_commit(),
            decl_fn_session_register_shutdown(),
            decl_fn_session_module_name(),
            decl_fn_session_set_save_handler(),
            decl_fn_elephc_session_encode(),
            decl_fn_elephc_session_decode(),
            decl_fn_elephc_session_send_cookie(),
            decl_fn_elephc_session_send_cache_headers(),
            decl_fn_elephc_ini_session_keys(),
            decl_fn_elephc_is_session_ini(),
            decl_fn_elephc_ini_get_raw(),
        ];
        declarations.extend([
            decl_fn_elephc_session_ini_perdir(),
            decl_fn_elephc_session_ini_bool(),
            decl_fn_elephc_session_bool_text(),
            decl_fn_elephc_session_remember_bool_text(),
            decl_extern_session_bool_text_set(),
            decl_extern_session_bool_text_has(),
            decl_extern_session_bool_text_get(),
            decl_fn_elephc_session_name_valid(),
            decl_fn_elephc_ini_session_details(),
            decl_fn_elephc_ini_session_detail_value(),
            decl_fn_elephc_ini_session_plain(),
        ]);
        declarations
    })
}
