//! Purpose:
//! Collects runtime emitters for system builtins, JSON, dates, regex, argv, and fatal helpers.
//! The module owns re-export wiring for helpers that bridge PHP semantics to libc or emitted state machines.
//!
//! Called from:
//! - `crate::runtime::emitters::emit_runtime()` during the system runtime section.
//!
//! Key details:
//! - System helpers must preserve PHP-visible behavior while crossing libc, syscall, JSON, regex, and date formatter boundaries.

pub mod build_argv;
pub mod date;
pub mod date_data;
pub mod checkdate;
pub mod date_default_timezone;
pub mod getdate;
pub mod getopt;
pub mod last_error;
pub mod assertions;
pub mod highlight;
pub mod ini_config;
pub mod ini_parse;
pub mod time_limit;
pub mod shutdown_functions;
pub mod tick_functions;
pub mod hrtime;
pub mod localtime;
pub mod getenv;
pub mod getenv_all;
pub mod json_decode;
pub mod json_decode_count;
pub mod json_decode_mixed;
pub mod json_decode_x86_64;
pub mod json_data;
pub mod json_depth;
pub mod json_last_error_msg;
pub mod json_validate;
pub mod json_encode_array_dynamic;
pub mod json_encode_array_int;
pub mod json_encode_array_str;
pub mod json_encode_assoc;
pub mod json_encode_bool;
pub mod json_encode_float;
pub mod json_ftoa;
pub mod json_integer_tree;
pub mod json_encode_null;
pub mod json_encode_enum;
pub mod json_encode_object;
pub mod json_encode_str;
pub mod json_encode_mixed;
pub mod json_pretty;
pub mod json_throw_error;
pub mod match_unhandled;
pub mod mktime;
pub mod pcre_to_posix;
pub mod pcntl;
pub mod pcntl_data;
pub mod preg_mark;
pub mod preg_match;
pub mod preg_match_all;
pub mod preg_match_all_capture;
pub mod preg_match_all_capture_window;
pub mod preg_replace;
pub mod preg_replace_callback;
pub mod preg_split;
pub mod preg_compiled;
pub mod preg_error_state;
pub mod preg_strip;
pub mod regex_locale;
pub mod serialize;
pub mod serialization_hooks;
pub mod shell_exec;
pub mod sigpipe;
pub mod stack_guard;
pub mod startup_locale;
pub mod unserialize;
pub mod strtotime;
pub mod time;
pub mod microtime;
pub mod php_uname;
pub mod php_binary;

pub use php_binary::emit_php_binary;

pub use build_argv::emit_build_argv;
pub use date::emit_date;
pub use date_data::emit_date_data;
pub use checkdate::emit_checkdate;
pub use getdate::emit_getdate;
pub use getopt::{emit_getopt, GETOPT_REST_INDEX};
pub use last_error::{emit_last_error, LAST_ERROR_TEXTS, LAST_ERROR_WORDS};
pub use highlight::{
    emit_highlight, emit_highlight_data, FLAG_BOX, FLAG_RETURN, HIGHLIGHT, KIND_FILE, KIND_SHOW,
    KIND_SOURCE, KIND_STRIP, RELEASE_FN as HIGHLIGHT_RELEASE_FN, SCAN_FN as HIGHLIGHT_SCAN_FN,
};
pub use assertions::{
    emit_assertions, emit_assertions_data, BINDING_CURRENT, BINDING_STARTUP, DESCRIPTION_STRICT,
};
pub use ini_config::{emit_ini_config, emit_ini_config_data};
pub use ini_parse::{emit_ini_parse_data, emit_parse_ini, CORE as PARSE_INI_CORE, FILE as PARSE_INI_FILE};
/// The kinds of the rows of the ini parser's constant table, for the lowering that builds it.
pub mod ini_parse_env {
    pub use super::ini_parse::{K_ARRAY, K_BINARY, K_FLOAT, K_STRING};
}
pub use time_limit::{
    emit_time_limit, emit_time_limit_data, MODE_PROF, MODE_VIRTUAL, TIME_LIMIT_WORDS,
};
pub use shutdown_functions::{emit_shutdown_functions, SHUTDOWN_WORDS};
pub use tick_functions::{emit_tick_functions, TICK_WORDS};
pub use hrtime::emit_hrtime;
pub use localtime::emit_localtime;
pub use date_default_timezone::emit_date_default_timezone;
pub use getenv::emit_getenv;
pub use getenv_all::emit_getenv_all;
pub use json_data::emit_json_data;
pub use json_decode::emit_json_decode;
pub use json_decode_count::emit_json_decode_count;
pub use json_decode_mixed::emit_json_decode_mixed;
pub use json_depth::{emit_json_depth_enter, emit_json_depth_exit};
pub use json_last_error_msg::emit_json_last_error_msg;
pub use json_validate::emit_json_validate;
pub use json_encode_array_dynamic::emit_json_encode_array_dynamic;
pub use json_encode_array_int::emit_json_encode_array_int;
pub use json_encode_array_str::emit_json_encode_array_str;
pub use json_encode_assoc::emit_json_encode_assoc;
pub use json_encode_bool::emit_json_encode_bool;
pub use json_encode_float::emit_json_encode_float;
pub use json_ftoa::emit_json_ftoa;
pub use json_integer_tree::emit_json_integer_tree;
pub use json_encode_null::emit_json_encode_null;
pub use json_encode_object::emit_json_encode_object;
pub use json_encode_str::emit_json_encode_str;
pub use json_encode_mixed::emit_json_encode_mixed;
pub use json_pretty::emit_json_pretty_helpers;
pub use json_throw_error::emit_json_throw_error;
pub use match_unhandled::emit_match_unhandled;
pub use sigpipe::emit_ignore_sigpipe;
pub use stack_guard::{
    emit_stack_limit_init, emit_stack_overflow, STACK_GUARD_RESERVE_BYTES,
    STACK_LIMIT_MAIN_SYMBOL, STACK_LIMIT_SYMBOL,
};
pub use microtime::emit_microtime;
pub use microtime::emit_microtime_build_into;
pub use microtime::emit_microtime_str;
pub use microtime::emit_microtime_mixed;
pub use mktime::emit_mktime;
pub use php_uname::emit_php_uname;
pub use pcre_to_posix::emit_pcre_to_posix;
pub use pcntl::{
    emit_pcntl_rusage_array, emit_pcntl_siginfo_array, emit_pcntl_signal_dispatch,
};
pub use pcntl_data::emit_pcntl_data;
pub use preg_mark::{emit_preg_capture_mark, emit_preg_mark_data};
pub use preg_match::emit_preg_match;
pub use preg_match_all::emit_preg_match_all;
pub use preg_replace::emit_preg_replace;
pub use preg_replace_callback::emit_preg_replace_callback;
pub use preg_split::emit_preg_split;
pub use preg_compiled::emit_preg_compiled;
pub use preg_error_state::{
    emit_preg_error_data, emit_preg_last_error_msg, emit_preg_exec_wrapper,
};
pub use preg_strip::emit_preg_strip;
pub use regex_locale::emit_prepare_regex_locale;
pub use serialize::emit_serialize;
pub use shell_exec::emit_shell_exec;
pub use startup_locale::{emit_startup_locale, emit_startup_locale_call, C_UTF8_LOCALE_NAME};
pub use strtotime::emit_strtotime;
pub use strtotime::emit_strtotime_data;
pub use strtotime::STRTOTIME_ISO_PAD_BUF_LEN;
pub use time::emit_time;
pub use unserialize::emit_unserialize;

#[cfg(test)]
pub mod json_compatibility_tests;
