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
use crate::parser::ast::{BinOp, CType, CastType, Expr, ExprKind, MagicConstant, Program, Stmt, TypeExpr};
use crate::span::Span;
use crate::synthetic_class::{class, e_array, e_array_assoc, e_binop, e_bool, e_call, e_cast,
    e_const, e_index, e_instance_of, e_int, e_method_call, e_neg, e_new, e_not, e_null,
    e_post_inc, e_static_prop, e_str, e_suppress, e_ternary, e_var,
    extern_fn, function, interface, internal_declarations, method, s_array_assign, s_assign,
    s_do_while, s_expr, s_for, s_foreach, s_global, s_if, s_return,
    s_return_void, s_static_prop_array_assign, s_static_prop_assign, s_throw, t_array,
    t_mixed, t_nullable, t_ptr, t_union
};
use crate::web_prelude::session_handlers;
use crate::web_prelude::session_storage;
use crate::web_prelude::session_settings::{self, sent_from, setting_guards, started_from};
use crate::web_prelude::PhpVersion;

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

/// `elephc_web_request_time_float` — the request start with its microseconds.
fn decl_extern_elephc_web_request_time_float() -> Stmt {
    extern_fn("elephc_web_request_time_float", "elephc_web")
        .returns(CType::Float)
        .build()
}

/// `elephc_web_response_start` — opens the response with PHP's own headers.
fn decl_extern_elephc_web_response_start() -> Stmt {
    extern_fn("elephc_web_response_start", "elephc_web")
        .param("php_version", CType::Str)
        .param("expose_php", CType::Str)
        .param("mimetype", CType::Str)
        .param("charset", CType::Str)
        .returns(CType::Void)
        .build()
}

/// `elephc_web_default_content_type` — follows a change of the two response defaults.
fn decl_extern_elephc_web_default_content_type() -> Stmt {
    extern_fn("elephc_web_default_content_type", "elephc_web")
        .param("mimetype", CType::Str)
        .param("charset", CType::Str)
        .returns(CType::Void)
        .build()
}

/// `elephc_web_handle_uncaught_exception` — transcribed from the PHP form.
fn decl_extern_elephc_web_handle_uncaught_exception() -> Stmt {
    extern_fn("elephc_web_handle_uncaught_exception", "elephc_web")
        .returns(CType::Void)
        .build()
}

/// `elephc_web_exit_pending` — tells an `exit()` unwinding the request from an exception.
fn decl_extern_elephc_web_exit_pending() -> Stmt {
    extern_fn("elephc_web_exit_pending", "elephc_web")
        .returns(CType::Int)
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

/// Announces the settled session ID to `SID` and to URL rewriting.
fn decl_extern_elephc_web_session_publish_id() -> Stmt {
    extern_fn("elephc_web_session_publish_id", "elephc_web")
        .param("source", CType::Int)
        .returns(CType::Void)
        .build()
}

/// Whether a session has started in this request.
fn decl_extern_elephc_web_session_sid_defined() -> Stmt {
    extern_fn("elephc_web_session_sid_defined", "elephc_web")
        .returns(CType::Int)
        .build()
}

/// The value of the `SID` constant.
fn decl_extern_elephc_web_session_sid() -> Stmt {
    extern_fn("elephc_web_session_sid", "elephc_web")
        .returns(CType::Str)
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

/// The extern `name` that converts a payload between one serialized array and session entries.
fn decl_extern_session_convert(name: &str) -> Stmt {
    extern_fn(name, "elephc_web")
        .param("data", CType::Ptr)
        .param("data_len", CType::Int)
        .param("binary", CType::Int)
        .returns(CType::Ptr)
        .build()
}

/// The runtime entry that leaves the root array of the next `serialize()` or `unserialize()` out
/// of the reference numbering, as the values of a session are numbered.
fn decl_extern_session_root_unnumbered() -> Stmt {
    extern_fn("__elephc_session_root_unnumbered", "elephc_web")
        .param("encode", CType::Int)
        .param("decode", CType::Int)
        .returns(CType::Void)
        .build()
}

/// `elephc_web_session_wire_complete` — whether a payload starts with one serialized value.
fn decl_extern_elephc_web_session_wire_complete() -> Stmt {
    extern_fn("elephc_web_session_wire_complete", "elephc_web")
        .param("data", CType::Ptr)
        .param("data_len", CType::Int)
        .returns(CType::Int)
        .build()
}

/// `elephc_web_session_file_warning` — why the files handler could not open the session file.
fn decl_extern_elephc_web_session_file_warning() -> Stmt {
    extern_fn("elephc_web_session_file_warning", "elephc_web")
        .returns(CType::Str)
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

/// Opens the response before any script code: `X-Powered-By` and the default `Content-type`.
fn decl_stmt_response_start() -> Stmt {
    use crate::shared_ini_prelude::read;
    s_expr(e_call("elephc_web_response_start", vec![
        e_const("PHP_VERSION"),
        read("expose_php"),
        read("default_mimetype"),
        read("default_charset"),
    ]))
}

/// The `$_SERVER` keys that name the script. A `--web` binary answers every path with its entry
/// script, so they describe it the way PHP does for a front controller: the source file, its
/// directory as the document root, and `/file.php` as the script's own URL path. The magic
/// constants are resolved against the entry file by the pipeline.
fn decl_stmts_script_keys() -> Vec<Stmt> {
    let magic = |constant| Expr::new(ExprKind::MagicConstant(constant), Span::synthetic());
    let script_name = || e_binop(e_str("/"), BinOp::Concat, e_call("basename", vec![magic(MagicConstant::File)]));
    vec![
        s_array_assign("_SERVER", e_str("SCRIPT_FILENAME"), magic(MagicConstant::File)),
        s_array_assign("_SERVER", e_str("DOCUMENT_ROOT"), magic(MagicConstant::Dir)),
        s_array_assign("_SERVER", e_str("SCRIPT_NAME"), script_name()),
        s_array_assign("_SERVER", e_str("PHP_SELF"), script_name()),
        s_array_assign("_SERVER", e_str("REQUEST_TIME_FLOAT"), e_call("elephc_web_request_time_float", vec![])),
    ]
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

/// `bootstrap 21` — transcribed from the PHP form.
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

/// Whether this request posts a body of the given (upper case) type. PHP only reads the body into
/// `$_POST` and `$_FILES` when the method is exactly `POST`.
fn posted_as(content_type: &str) -> Expr {
    e_binop(
        e_binop(e_call("elephc_web_method", vec![]), BinOp::StrictEq, e_str("POST")),
        BinOp::And,
        e_binop(
            e_call("strpos", vec![e_call("strtoupper", vec![e_var("__elephc_ct")]), e_str(content_type)]),
            BinOp::StrictNotEq,
            e_bool(false),
        ),
    )
}

/// `bootstrap 24` — transcribed from the PHP form.
fn decl_stmt_bootstrap_24() -> Stmt {
    s_if(
        posted_as("APPLICATION/X-WWW-FORM-URLENCODED"),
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
        posted_as("MULTIPART/FORM-DATA"),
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
                    s_expr(e_call("__elephc_session_parent_open", vec![e_str("")])),
                    s_expr(e_call("elephc_web_session_set_save_path", vec![e_var("path")])),
                    s_expr(e_call("elephc_web_session_set_name", vec![e_var("name")])),
                    s_static_prop_assign("__ElephcSessionState", "parentOpen", e_bool(true)),
                    s_return(e_bool(true)),
                ]),
        )
        .method(
            method("close")
                .returns(TypeExpr::Bool)
                .body(vec![
                    s_if(
                        e_not(e_call("__elephc_session_parent_open", vec![e_str("close")])),
                        vec![s_return(e_bool(false))],
                        vec![],
                        None,
                    ),
                    s_static_prop_assign("__ElephcSessionState", "parentOpen", e_bool(false)),
                    s_return(e_binop(e_call("elephc_web_session_abort", vec![e_call("elephc_web_session_get_id", vec![]), e_call("elephc_web_session_get_save_path", vec![])]), BinOp::StrictEq, e_int(1))),
                ]),
        )
        .method(
            method("read")
                .param("id", TypeExpr::Str)
                .returns(t_union(vec![TypeExpr::Str, TypeExpr::False]))
                .body(vec![
                    s_if(
                        e_not(e_call("__elephc_session_parent_open", vec![e_str("read")])),
                        vec![s_return(e_bool(false))],
                        vec![],
                        None,
                    ),
                    s_assign("data", e_call("__elephc_session_read_file", vec![e_var("id"), e_call("elephc_web_session_get_save_path", vec![]), e_int(0)])),
                    s_if(
                        e_binop(e_call("elephc_web_session_last_read_ok", vec![]), BinOp::StrictNotEq, e_int(1)),
                        vec![
                            s_assign("why", e_call("elephc_web_session_file_warning", vec![])),
                            s_if(
                                e_binop(e_var("why"), BinOp::StrictNotEq, e_str("")),
                                vec![s_expr(e_call("__elephc_web_trigger_error", vec![e_binop(e_str("SessionHandler::read(): "), BinOp::Concat, e_var("why")), e_const("E_WARNING")]))],
                                vec![],
                                None,
                            ),
                            s_return(e_bool(false)),
                        ],
                        vec![],
                        None,
                    ),
                    s_return(e_var("data")),
                ]),
        )
        .method(
            method("write")
                .param("id", TypeExpr::Str)
                .param("data", TypeExpr::Str)
                .returns(TypeExpr::Bool)
                .body(vec![
                    s_if(
                        e_not(e_call("__elephc_session_parent_open", vec![e_str("write")])),
                        vec![s_return(e_bool(false))],
                        vec![],
                        None,
                    ),
                    s_if(
                        e_binop(e_call("__elephc_session_write_file", vec![e_var("id"), e_call("elephc_web_session_get_save_path", vec![]), e_var("data")]), BinOp::StrictEq, e_int(1)),
                        vec![s_return(e_bool(true))],
                        vec![],
                        None,
                    ),
                    s_assign("why", e_call("elephc_web_session_file_warning", vec![])),
                    s_if(
                        e_binop(e_var("why"), BinOp::StrictNotEq, e_str("")),
                        vec![s_expr(e_call("__elephc_web_trigger_error", vec![e_binop(e_str("SessionHandler::write(): "), BinOp::Concat, e_var("why")), e_const("E_WARNING")]))],
                        vec![],
                        None,
                    ),
                    s_return(e_bool(false)),
                ]),
        )
        .method(
            method("destroy")
                .param("id", TypeExpr::Str)
                .returns(TypeExpr::Bool)
                .body(vec![
                    s_if(
                        e_not(e_call("__elephc_session_parent_open", vec![e_str("destroy")])),
                        vec![s_return(e_bool(false))],
                        vec![],
                        None,
                    ),
                    s_return(e_binop(e_call("elephc_web_session_destroy", vec![e_var("id"), e_call("elephc_web_session_get_save_path", vec![])]), BinOp::StrictEq, e_int(1))),
                ]),
        )
        .method(
            method("gc")
                .param("max_lifetime", TypeExpr::Int)
                .returns(t_union(vec![TypeExpr::Int, TypeExpr::False]))
                .body(vec![
                    s_if(
                        e_not(e_call("__elephc_session_parent_open", vec![e_str("gc")])),
                        vec![s_return(e_bool(false))],
                        vec![],
                        None,
                    ),
                    s_return(e_call("elephc_web_session_gc", vec![e_call("elephc_web_session_get_save_path", vec![]), e_var("max_lifetime")])),
                ]),
        )
        .method(
            method("create_sid")
                .returns(TypeExpr::Str)
                .body(vec![
                    s_expr(e_call("__elephc_session_parent_open", vec![e_str("")])),
                    s_return(e_call("elephc_web_session_create_id", vec![e_str("")])),
                ]),
        )
        .build()
}

/// `__ElephcSessionState` — transcribed from the PHP form.
fn decl_class_elephcsessionstate() -> Stmt {
    session_handlers::state_props(class("__ElephcSessionState"))
        .static_prop("shutdown", TypeExpr::Bool, Some(e_bool(true)))
        .static_prop("snapshot", TypeExpr::Str, Some(e_str("")))
        .static_prop("snapshotValid", TypeExpr::Bool, Some(e_bool(false)))
        .static_prop("sendCookie", TypeExpr::Bool, Some(e_bool(false)))
        // True once this request has started a session, even after closing it.
        .static_prop("hasVars", TypeExpr::Bool, Some(e_bool(false)))
        // True while `SessionHandler` holds the default storage open.
        .static_prop("parentOpen", TypeExpr::Bool, Some(e_bool(false)))
        // Where the script started the session, for the warnings that name it.
        .static_prop("startedFile", TypeExpr::Str, Some(e_str("")))
        .static_prop("startedLine", TypeExpr::Int, Some(e_int(0)))
        // The text each session directive had before this request first tried to change it.
        // php-src restores an entry only when it is marked modified, so `ini_restore()` does
        // nothing for a directive that is not a key here.
        .static_prop("modifiedIni", t_array(), Some(e_array(vec![])))
        .build()
}

/// `error_log` — transcribed from the PHP form.
fn decl_fn_error_log() -> Stmt {
    function("error_log")
        .param("message", TypeExpr::Str)
        .param_default("message_type", TypeExpr::Int, e_int(0))
        .param_default("destination", t_nullable(TypeExpr::Str), e_null())
        .param_default("additional_headers", t_nullable(TypeExpr::Str), e_null())
        .returns(TypeExpr::Bool)
        .body(vec![
            s_if(
                e_binop(e_var("message_type"), BinOp::StrictEq, e_int(3)),
                vec![
                    s_if(
                        e_binop(e_var("destination"), BinOp::StrictEq, e_null()),
                        vec![
                            s_return(e_bool(false)),
                        ],
                        vec![],
                        None,
                    ),
                    s_assign("__elephc_el_fh", e_call("fopen", vec![e_cast(CastType::String, e_var("destination")), e_str("a")])),
                    s_if(
                        e_binop(e_var("__elephc_el_fh"), BinOp::StrictEq, e_bool(false)),
                        vec![
                            s_return(e_bool(false)),
                        ],
                        vec![],
                        None,
                    ),
                    s_expr(e_call("fwrite", vec![e_var("__elephc_el_fh"), e_var("message")])),
                    s_expr(e_call("fclose", vec![e_var("__elephc_el_fh")])),
                    s_return(e_bool(true)),
                ],
                vec![],
                None,
            ),
            s_if(
                e_binop(e_var("message_type"), BinOp::StrictEq, e_int(0)),
                vec![
                    s_assign("__elephc_el_m", e_var("message")),
                    s_if(
                        e_binop(e_binop(e_var("__elephc_el_m"), BinOp::StrictEq, e_str("")), BinOp::Or, e_binop(e_call("substr", vec![e_var("__elephc_el_m"), e_neg(e_int(1))]), BinOp::StrictNotEq, e_str("\n"))),
                        vec![
                            s_assign("__elephc_el_m", e_binop(e_var("__elephc_el_m"), BinOp::Concat, e_str("\n"))),
                        ],
                        vec![],
                        None,
                    ),
                    s_expr(e_call("fwrite", vec![e_const("STDERR"), e_var("__elephc_el_m")])),
                    s_return(e_bool(true)),
                ],
                vec![],
                None,
            ),
            s_if(
                e_binop(e_var("message_type"), BinOp::StrictEq, e_int(1)),
                vec![
                    s_expr(e_call("fwrite", vec![e_const("STDERR"), e_binop(e_binop(e_binop(e_binop(e_binop(e_str("error_log(): mail delivery (type 1) is not supported under --web"), BinOp::Concat, e_str(" [to=")), BinOp::Concat, e_cast(CastType::String, e_var("destination"))), BinOp::Concat, e_str(", headers=")), BinOp::Concat, e_cast(CastType::String, e_var("additional_headers"))), BinOp::Concat, e_str("]\n"))])),
                ],
                vec![],
                None,
            ),
            s_return(e_bool(false)),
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
                    s_expr(e_call("__elephc_web_trigger_error", vec![started_from(e_str("session_start(): Ignoring session_start() because a session is already active"), true), e_const("E_NOTICE")])),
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
                        e_binop(e_call("__elephc_session_request_id", vec![e_var("_COOKIE"), e_var("name")]), BinOp::StrictNotEq, e_str("")),
                        vec![
                            s_assign("id", e_call("__elephc_session_request_id", vec![e_var("_COOKIE"), e_var("name")])),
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
                        e_binop(e_call("__elephc_session_request_id", vec![e_var("_GET"), e_var("name")]), BinOp::StrictNotEq, e_str("")),
                        vec![
                            s_assign("id", e_call("__elephc_session_request_id", vec![e_var("_GET"), e_var("name")])),
                            s_assign("__elephc_supplied_id", e_bool(true)),
                            s_assign("__elephc_from_global", e_bool(true)),
                        ],
                        vec![
                        (e_binop(e_call("__elephc_session_request_id", vec![e_var("_POST"), e_var("name")]), BinOp::StrictNotEq, e_str("")), vec![
                            s_assign("id", e_call("__elephc_session_request_id", vec![e_var("_POST"), e_var("name")])),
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
                        e_not(session_handlers::call_user("open", e_str("session_start(): "), vec![e_var("save_path"), e_var("name")])),
                        vec![
                            s_expr(session_handlers::call_user("close", e_str("session_start(): "), vec![])),
                            s_expr(e_call("elephc_web_session_set_status", vec![e_const("PHP_SESSION_NONE")])),
                            s_expr(e_call("elephc_web_session_clear_id", vec![])),
                            s_expr(e_call("__elephc_session_storage_warning", vec![e_str("session_start(): "), e_str("Failed to initialize storage module")])),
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
                                session_handlers::user_has("validateId"),
                                vec![
                                    s_assign("__elephc_id_ok", session_handlers::call_user("validate", e_str("session_start(): "), vec![e_var("id")])),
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
                                session_handlers::user_has("create_sid"),
                                vec![
                                    s_assign("id", session_handlers::call_user("create_sid", e_str("session_start(): "), vec![])),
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
                            vec![s_expr(session_handlers::call_user("close", e_str("session_start(): "), vec![]))],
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
            s_static_prop_assign("__ElephcSessionState", "hasVars", e_bool(true)),
            s_static_prop_assign("__ElephcSessionState", "snapshot", e_str("")),
            s_static_prop_assign("__ElephcSessionState", "snapshotValid", e_bool(false)),
            s_if(
                e_binop(e_binop(e_var("__elephc_h"), BinOp::StrictNotEq, e_null()), BinOp::And, e_instance_of(e_var("__elephc_h"), "SessionHandlerInterface")),
                vec![
                    s_assign("__elephc_hraw", session_handlers::call_user("read", e_str("session_start(): "), vec![e_cast(CastType::String, e_var("id"))])),
                    s_if(
                        e_binop(e_var("__elephc_hraw"), BinOp::StrictEq, e_bool(false)),
                        vec![
                            s_expr(session_handlers::call_user("close", e_str("session_start(): "), vec![])),
                            s_expr(e_call("elephc_web_session_set_status", vec![e_const("PHP_SESSION_NONE")])),
                            s_expr(e_call("elephc_web_session_clear_id", vec![])),
                            s_expr(e_call("__elephc_session_storage_warning", vec![e_str("session_start(): "), e_str("Failed to read session data")])),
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
                            s_if(
                                e_not(e_call("__elephc_session_decode", vec![e_cast(CastType::String, e_var("__elephc_hraw")), e_str("session_start(): ")])),
                                vec![s_return(e_bool(false))],
                                vec![],
                                None,
                            ),
                        ],
                        vec![],
                        None,
                    ),
                    s_if(
                        e_binop(e_var("read_and_close"), BinOp::StrictEq, e_int(1)),
                        vec![
                            s_expr(session_handlers::call_user("close", e_str("session_start(): "), vec![])),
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
                        s_expr(e_call("elephc_web_session_clear_id", vec![])),
                        s_expr(e_call("__elephc_session_storage_warning", vec![e_str("session_start(): "), e_str("Failed to read session data")])),
                        s_return(e_bool(false)),
                    ],
                    vec![],
                    None,
                ),
                s_if(
                    e_binop(e_var("__elephc_fraw"), BinOp::StrictNotEq, e_str("")),
                    vec![
                        s_if(
                                e_not(e_call("__elephc_session_decode", vec![e_var("__elephc_fraw"), e_str("session_start(): ")])),
                                vec![s_return(e_bool(false))],
                                vec![],
                                None,
                            ),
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
            s_expr(e_call("elephc_web_session_publish_id", vec![e_ternary(e_var("__elephc_from_cookie"), e_int(0), e_int(1))])),
            // php records the calling line here; an automatic start has no line to name.
            s_if(
                e_binop(e_call("elephc_web_session_get_auto_start", vec![]), BinOp::StrictEq, e_int(0)),
                vec![
                    s_assign("__elephc_site", e_new("Exception", vec![e_str("")])),
                    s_static_prop_assign("__ElephcSessionState", "startedFile", e_method_call(e_var("__elephc_site"), "getFile", vec![])),
                    s_static_prop_assign("__ElephcSessionState", "startedLine", e_method_call(e_var("__elephc_site"), "getLine", vec![])),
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

/// `session_id` — transcribed from the PHP form.
fn decl_fn_session_id() -> Stmt {
    function("session_id")
        // `false` is what `session_id()` itself may answer: php turns it into an empty string.
        .param_default("id", t_union(vec![TypeExpr::Str, TypeExpr::False, TypeExpr::Void]), e_null())
        .returns(t_union(vec![TypeExpr::Str, TypeExpr::False]))
        .body(setting_guards(
            "session_id",
            "Session ID",
            Some("id"),
            Some(e_binop(e_call("elephc_web_session_get_use_cookies", vec![]), BinOp::StrictEq, e_int(1))),
        ).into_iter().chain(vec![
            s_assign("old", e_call("elephc_web_session_get_id", vec![])),
            s_if(
                e_binop(e_var("id"), BinOp::StrictNotEq, e_null()),
                vec![
                    // PHP 8.5.13 validates the whole ID. The bridge stores IDs as
                    // C strings, so an embedded NUL would otherwise become a
                    // truncated but "valid" prefix; clear the ID instead so the
                    // next session_start() generates a fresh one.
                    s_if(
                        e_binop(
                            e_binop(e_cast(CastType::String, e_var("id")), BinOp::StrictEq, e_str("")),
                            BinOp::Or,
                            e_binop(e_call("strpos", vec![e_cast(CastType::String, e_var("id")), e_str("\0")]), BinOp::StrictNotEq, e_bool(false)),
                        ),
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
        ]).collect())
        .build()
}

/// Emits the upload-progress `Error` guard for a session setting change.
///
/// php-src runs `SESSION_CHECK_UPLOAD_PROGRESS_STATE` inside every session INI
/// modify handler: after the caller's own active-session/header checks and before
/// the value is applied. `changed` is true when this call supplies a new value.
pub(super) fn session_upload_progress_guard(changed: Expr) -> Stmt {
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

/// `session_regenerate_id` — transcribed from the PHP form.
fn decl_fn_session_regenerate_id() -> Stmt {
    function("session_regenerate_id")
        .param_default("delete_old", TypeExpr::Bool, e_bool(false))
        .returns(TypeExpr::Bool)
        .body(vec![
            s_if(
                e_binop(e_call("elephc_web_session_get_status", vec![]), BinOp::StrictNotEq, e_const("PHP_SESSION_ACTIVE")),
                vec![
                    s_expr(e_call("__elephc_web_trigger_error", vec![started_from(e_str("session_regenerate_id(): Session ID cannot be regenerated when there is no active session"), false), e_const("E_WARNING")])),
                    s_return(e_bool(false)),
                ],
                vec![],
                None,
            ),
            s_if(
                e_call("__elephc_headers_sent", vec![]),
                vec![
                    s_expr(e_call("__elephc_web_trigger_error", vec![sent_from(e_str("session_regenerate_id(): Session ID cannot be regenerated")), e_const("E_WARNING")])),
                    s_return(e_bool(false)),
                ],
                vec![],
                None,
            ),
            s_assign("old_id", e_call("elephc_web_session_get_id", vec![])),
            s_assign("save_path", e_call("elephc_web_session_get_save_path", vec![])),
            s_assign("__elephc_h", e_static_prop("__ElephcSessionState", "handler")),

            // An old session that is destroyed is not serialized, and one that cannot be
            // encoded is stored empty.
            s_assign("__elephc_current", e_str("")),
            s_if(
                e_not(e_var("delete_old")),
                vec![
                    s_assign("__elephc_encoded", e_call("__elephc_session_encode", vec![e_str("session_regenerate_id(): ")])),
                    s_if(
                        e_binop(e_var("__elephc_encoded"), BinOp::StrictNotEq, e_bool(false)),
                        vec![s_assign("__elephc_current", e_cast(CastType::String, e_var("__elephc_encoded")))],
                        vec![],
                        None,
                    ),
                ],
                vec![],
                None,
            ),
            s_if(
                e_var("delete_old"),
                vec![
                    s_if(
                        e_binop(e_binop(e_var("__elephc_h"), BinOp::StrictNotEq, e_null()), BinOp::And, e_instance_of(e_var("__elephc_h"), "SessionHandlerInterface")),
                        vec![
                            s_if(
                                e_not(session_handlers::call_user("destroy", e_str("session_regenerate_id(): "), vec![e_var("old_id")])),
                                vec![
                                    s_expr(session_handlers::call_user("close", e_str("session_regenerate_id(): "), vec![])),
                                    s_expr(e_call("elephc_web_session_set_status", vec![e_const("PHP_SESSION_NONE")])),
                                    s_expr(e_call("__elephc_session_storage_warning", vec![e_str("session_regenerate_id(): "), e_str("Session object destruction failed. ID")])),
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
                                s_expr(e_call("elephc_web_session_set_status", vec![e_const("PHP_SESSION_NONE")])),
                                    s_expr(e_call("__elephc_session_storage_warning", vec![e_str("session_regenerate_id(): "), e_str("Session object destruction failed. ID")])),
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
                            e_not(session_handlers::call_user("write", e_str("session_regenerate_id(): "), vec![e_var("old_id"), e_var("__elephc_current")])),
                            vec![
                                s_expr(session_handlers::call_user("close", e_str("session_regenerate_id(): "), vec![])),
                                    s_expr(e_call("elephc_web_session_set_status", vec![e_const("PHP_SESSION_NONE")])),
                                    s_expr(e_call("__elephc_session_storage_warning", vec![e_str("session_regenerate_id(): "), e_str("Session write failed. ID")])),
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
                            s_expr(e_call("elephc_web_session_set_status", vec![e_const("PHP_SESSION_NONE")])),
                                    s_expr(e_call("__elephc_session_storage_warning", vec![e_str("session_regenerate_id(): "), e_str("Session write failed. ID")])),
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
                    s_expr(session_handlers::call_user("close", e_str("session_regenerate_id(): "), vec![])),
                ],
                vec![],
                None,
            ),
            s_if(
                e_binop(e_var("__elephc_h"), BinOp::StrictNotEq, e_null()),
                vec![
                    s_if(
                        e_not(session_handlers::call_user("open", e_str("session_regenerate_id(): "), vec![e_var("save_path"), e_call("elephc_web_session_get_name", vec![])])),
                        vec![
                            s_expr(e_call("elephc_web_session_set_status", vec![e_const("PHP_SESSION_NONE")])),
                            s_throw(e_new("Error", vec![e_binop(e_binop(e_str("Failed to open session: user (path: "), BinOp::Concat, e_var("save_path")), BinOp::Concat, e_str(")"))])),
                        ],
                        vec![],
                        None,
                    ),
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
                            session_handlers::user_has("create_sid"),
                            vec![
                                s_assign("new_id", session_handlers::call_user("create_sid", e_str("session_regenerate_id(): "), vec![])),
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
                            session_handlers::user_has("validateId"),
                            vec![
                                s_assign("__elephc_collision", session_handlers::call_user("validate", e_str("session_regenerate_id(): "), vec![e_var("new_id")])),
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
                        e_binop(session_handlers::call_user("read", e_str("session_regenerate_id(): "), vec![e_var("new_id")]), BinOp::StrictEq, e_bool(false)),
                        vec![
                            s_expr(session_handlers::call_user("close", e_str("session_regenerate_id(): "), vec![])),
                            s_expr(e_call("elephc_web_session_set_status", vec![e_const("PHP_SESSION_NONE")])),
                            s_throw(e_new("Error", vec![e_binop(e_binop(e_str("Failed to create(read) session ID: user (path: "), BinOp::Concat, e_var("save_path")), BinOp::Concat, e_str(")"))])),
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
            s_expr(e_call("elephc_web_session_publish_id", vec![e_neg(e_int(1))])),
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
            // While a session is active its handler makes the ID, and may refuse one already used.
            s_if(
                e_binop(
                    e_binop(e_static_prop("__ElephcSessionState", "handler"), BinOp::StrictNotEq, e_null()),
                    BinOp::And,
                    e_binop(
                        e_not(e_static_prop("__ElephcSessionState", "inHandler")),
                        BinOp::And,
                        e_binop(e_call("elephc_web_session_get_status", vec![]), BinOp::StrictEq, e_const("PHP_SESSION_ACTIVE")),
                    ),
                ),
                vec![
                    s_assign("attempt", e_int(0)),
                    s_do_while(
                        vec![
                            s_assign("user_id", session_handlers::call_user("create_sid", e_str("session_create_id(): "), vec![])),
                            s_assign("used", e_binop(
                                session_handlers::user_has("validateId"),
                                BinOp::And,
                                session_handlers::call_user("validate", e_str("session_create_id(): "), vec![e_var("user_id")]),
                            )),
                            s_assign("attempt", e_binop(e_var("attempt"), BinOp::Add, e_int(1))),
                        ],
                        e_binop(e_var("used"), BinOp::And, e_binop(e_var("attempt"), BinOp::Lt, e_int(3))),
                    ),
                    s_if(
                        e_var("used"),
                        vec![
                            s_expr(e_call("__elephc_web_trigger_error", vec![e_str("session_create_id(): Failed to create new ID"), e_const("E_WARNING")])),
                            s_return(e_bool(false)),
                        ],
                        vec![],
                        None,
                    ),
                    s_return(e_binop(e_var("prefix"), BinOp::Concat, e_var("user_id"))),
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
                    s_return(session_handlers::call_user("gc", e_str("session_gc(): "), vec![e_var("maxlifetime")])),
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
                    s_expr(session_handlers::call_user("close", e_str("session_abort(): "), vec![])),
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
                    s_if(
                        e_not(session_handlers::call_user("open", e_str("session_reset(): "), vec![e_call("elephc_web_session_get_save_path", vec![]), e_call("elephc_web_session_get_name", vec![])])),
                        vec![
                            s_expr(e_call("session_abort", vec![])),
                            s_expr(e_call("__elephc_session_storage_warning", vec![e_str("session_reset(): "), e_str("Failed to initialize storage module")])),
                            s_return(e_bool(false)),
                        ],
                        vec![],
                        None,
                    ),
                    s_assign("raw", e_cast(CastType::String, session_handlers::call_user("read", e_str("session_reset(): "), vec![e_var("id")]))),
                    s_if(
                        e_binop(e_var("raw"), BinOp::StrictNotEq, e_str("")),
                        vec![
                            s_return(e_call("__elephc_session_decode", vec![e_var("raw"), e_str("session_reset(): ")])),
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
                        s_return(e_call("__elephc_session_decode", vec![e_var("raw"), e_str("session_reset(): ")])),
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

/// `session_register_shutdown` — transcribed from the PHP form.
fn decl_fn_session_register_shutdown() -> Stmt {
    function("session_register_shutdown")
        .returns(TypeExpr::Void)
        .body(vec![
            s_static_prop_assign("__ElephcSessionState", "shutdown", e_bool(true)),
        ])
        .build()
}

/// `__elephc_session_send_cookie` — transcribed from the PHP form.
fn decl_fn_elephc_session_send_cookie() -> Stmt {
    function("__elephc_session_send_cookie")
        .param_default("fn", TypeExpr::Str, e_str("session_start"))
        .returns(TypeExpr::Bool)
        .body(vec![
            s_if(
                e_call("__elephc_headers_sent", vec![]),
                vec![
                    s_expr(e_call("__elephc_web_trigger_error", vec![
                        sent_from(e_binop(e_var("fn"), BinOp::Concat, e_str("(): Session cookie cannot be sent"))),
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
            s_if(
                e_binop(
                    e_binop(e_var("limiter"), BinOp::StrictNotEq, e_str("")),
                    BinOp::And,
                    e_call("__elephc_headers_sent", vec![]),
                ),
                vec![
                    s_expr(e_call("__elephc_web_trigger_error", vec![
                        sent_from(e_str("session_start(): Session cache limiter cannot be sent")),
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

/// `ini_restore($option)` for a web build.
///
/// Session directives go back to the value they had before the first change of this request,
/// through the same checks as `ini_set()`. The shared Core and mbstring restores stay identical
/// to the CLI declaration; this declaration comes first and wins the redeclaration guard.
fn decl_fn_ini_restore() -> Stmt {
    let original = || e_index(e_static_prop("__ElephcSessionState", "modifiedIni"), e_var("option"));
    function("ini_restore")
        .param("option", TypeExpr::Str)
        .returns(TypeExpr::Void)
        .body(vec![
            s_global("__elephc_zip_open_basedir"),
            s_if(
                e_call("__elephc_is_session_ini", vec![e_var("option")]),
                vec![
                    s_if(
                        e_call("isset", vec![original()]),
                        vec![s_if(
                            e_call("__elephc_session_ini_apply", vec![e_str("ini_restore"), e_var("option"), e_cast(CastType::String, original())]),
                            vec![s_static_prop_array_assign("__ElephcSessionState", "modifiedIni", e_var("option"), e_null())],
                            vec![],
                            None,
                        )],
                        vec![],
                        None,
                    ),
                    s_return_void(),
                ],
                vec![],
                None,
            ),
            crate::shared_ini_prelude::memory_limit_restore(),
            crate::shared_ini_prelude::directive(
                elephc_builtin_contract::mbstring_abi::ini::INI_RESTORE, true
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
            crate::shared_ini_prelude::directive(elephc_builtin_contract::mbstring_abi::ini::INI_GET, true),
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

/// `elephc_web_remove_cookie` drops the pending cookies of one name before the session's own.
fn decl_extern_elephc_web_remove_cookie() -> Stmt {
    extern_fn("elephc_web_remove_cookie", "elephc_web")
        .param("name", CType::Str)
        .returns(CType::Void)
        .build()
}

/// `elephc_web_session_bool_text_set` keeps the text of a boolean session directive.
fn decl_extern_session_bool_text_set() -> Stmt {
    extern_fn("elephc_web_session_bool_text_set", "elephc_web")
        .param("option", CType::Str)
        .param("value", CType::Str)
        .returns(CType::Void)
        .build()
}

/// `elephc_web_session_bool_text_has` tells whether a text was kept for the directive.
fn decl_extern_session_bool_text_has() -> Stmt {
    extern_fn("elephc_web_session_bool_text_has", "elephc_web")
        .param("option", CType::Str)
        .returns(CType::Int)
        .build()
}

/// `elephc_web_session_bool_text_get` reads the kept text of the directive.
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
        crate::shared_ini_prelude::directive(elephc_builtin_contract::mbstring_abi::ini::INI_SET, true),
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
            s_assign("old", e_call("__elephc_ini_get_raw", vec![e_var("option")])),
            s_if(
                e_not(e_call("__elephc_session_ini_apply", vec![e_str("ini_set"), e_var("option"), e_cast(CastType::String, e_var("value"))])),
                vec![
                    s_return(e_bool(false)),
                ],
                vec![],
                None,
            ),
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
            decl_extern_elephc_web_request_time_float(),
            decl_extern_elephc_web_response_start(),
            decl_extern_elephc_web_default_content_type(),
            decl_extern_elephc_web_handle_uncaught_exception(),
            decl_extern_elephc_web_exit_pending(),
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
            decl_extern_elephc_web_session_get_id(),
            decl_extern_elephc_web_session_set_id(),
            decl_extern_elephc_web_session_clear_id(),
            decl_extern_elephc_web_session_publish_id(),
            decl_extern_elephc_web_session_sid_defined(),
            decl_extern_elephc_web_session_sid(),
            decl_extern_elephc_web_remove_cookie(),
            decl_extern_session_bool_text_set(),
            decl_extern_session_bool_text_has(),
            decl_extern_session_bool_text_get(),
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
            decl_extern_session_convert("elephc_web_session_array_to_wire"),
            decl_extern_session_convert("elephc_web_session_wire_to_array"),
            decl_extern_session_root_unnumbered(),
            decl_extern_elephc_web_session_wire_complete(),
            decl_extern_elephc_web_session_file_warning(),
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
            decl_stmt_response_start(),
            decl_stmt_bootstrap_1(),
            decl_stmt_bootstrap_2(),
            decl_stmt_bootstrap_3(),
            decl_stmt_bootstrap_4(),
            decl_stmt_bootstrap_5(),
            decl_stmt_bootstrap_6(),
            decl_stmt_bootstrap_7(),
            decl_stmt_bootstrap_8(),
            decl_stmt_bootstrap_9(),
            decl_stmt_bootstrap_10(),
            decl_stmt_bootstrap_11(),
            decl_stmt_bootstrap_12(),
            decl_stmt_bootstrap_13(),
            decl_stmt_bootstrap_14(),
            decl_stmt_bootstrap_15(),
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
        declarations.extend(decl_stmts_script_keys());
        if populate_environment {
            declarations.extend([decl_stmt_bootstrap_34(), decl_stmt_bootstrap_35()]);
        }
        declarations.extend([
            decl_stmt_bootstrap_36(),
            decl_stmt_bootstrap_37(),
            decl_stmt_bootstrap_38(),
            decl_fn_elephc_session_stage_bytes(),
            decl_fn_elephc_session_copy_bytes(),
            decl_fn_elephc_session_read_file(),
            decl_fn_elephc_session_write_file(),
            decl_fn_elephc_session_snapshot_bytes(),
            session_storage::decl_fn_convert(),
            session_storage::decl_fn_encode(),
            session_storage::decl_fn_decode(),
            session_storage::decl_fn_session_encode(),
            session_storage::decl_fn_session_decode(),
            session_storage::decl_fn_storage_warning(),
            session_storage::decl_fn_save(),
            session_storage::decl_fn_shutdown(),
            session_storage::decl_fn_request_end(),
            session_storage::decl_fn_close_alias("session_write_close"),
            session_storage::decl_fn_close_alias("session_commit"),
            session_storage::decl_fn_session_destroy(),
            session_storage::decl_fn_parent_open(),
            session_storage::decl_fn_request_id(),
            session_storage::decl_fn_sid(),
            decl_class_sessionhandler(),
            decl_class_elephcsessionstate(),
            decl_fn_error_log(),
            session_settings::decl_fn_trigger_error(),
            session_settings::decl_fn_sent_from(),
            session_settings::decl_fn_started_from(),
            session_settings::decl_fn_session_start(),
            decl_fn_elephc_session_start_core(),
            decl_fn_session_id(),
            session_settings::decl_fn_session_name(),
            decl_fn_session_status(),
            decl_fn_session_unset(),
            session_settings::decl_fn_session_save_path(),
            decl_fn_session_regenerate_id(),
            decl_fn_session_create_id(),
            decl_fn_session_gc(),
            decl_fn_session_abort(),
            decl_fn_session_reset(),
            session_settings::decl_fn_session_cache_limiter(),
            session_settings::decl_fn_session_cache_expire(),
            decl_fn_session_get_cookie_params(),
            session_settings::decl_fn_session_set_cookie_params(),
            decl_fn_session_register_shutdown(),
            session_settings::decl_fn_session_module_name(),
            decl_fn_elephc_session_send_cookie(),
            decl_fn_elephc_session_send_cache_headers(),
            decl_fn_elephc_ini_session_keys(),
            decl_fn_elephc_is_session_ini(),
            decl_fn_ini_restore(),
            decl_fn_elephc_ini_get_raw(),
            decl_fn_elephc_request_merge(),
        ]);
        declarations.extend(session_handlers::with_handlers());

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
        // (`E_WARNING` + `false`). Derived from `CORE_LOADED_EXTENSIONS`, lowercased, plus
        // `'session'` (the extra module a `--web` binary registers), so the filter list cannot
        // drift from the `extension_loaded()`/`get_loaded_extensions()` set.
        declarations.push(opcache_prelude::ini_module_known_declaration(true));

        declarations.extend([
            decl_fn_ini_get(),
            decl_fn_elephc_session_ini_perdir(),
            session_settings::decl_fn_ini_bool(),
            session_settings::decl_fn_bool_text(),
            session_settings::decl_fn_ini_apply(),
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
        ]);
        declarations.extend(crate::shared_ini_prelude::output_buffering_start(ini_overrides));
        declarations.extend([
            decl_stmt_bootstrap_39(),
            decl_stmt_bootstrap_40(),
            decl_stmt_bootstrap_41(),
            decl_stmt_bootstrap_42(),
            decl_stmt_bootstrap_43(),
            decl_stmt_bootstrap_44(),
        ]);

        declarations
    })
}
