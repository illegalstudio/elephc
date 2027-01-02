//! Purpose:
//! Collects runtime emitters for system builtins, JSON, dates, regex, argv, and fatal helpers.
//! The module owns re-export wiring for helpers that bridge PHP semantics to libc or emitted state machines.
//!
//! Called from:
//! - `crate::codegen_support::runtime::emitters::emit_runtime()` during the system runtime section.
//!
//! Key details:
//! - System helpers must preserve PHP-visible behavior while crossing libc, syscall, JSON, regex, and date formatter boundaries.

mod build_argv;
mod date;
mod date_data;
mod checkdate;
mod date_default_timezone;
mod getdate;
mod getopt;
mod last_error;
mod locale_info;
mod process_info;
mod process_title;
pub(crate) mod exec;
pub(crate) mod mail;
mod syslog;
mod time_sleep;
mod assertions;
mod browscap;
mod highlight;
mod ini_config;
mod ini_parse;
mod time_limit;
mod shutdown_functions;
mod tick_functions;
mod hrtime;
mod localtime;
mod getenv;
mod getenv_all;
mod json_decode;
mod json_decode_count;
mod json_decode_mixed;
mod json_decode_x86_64;
mod json_data;
mod json_depth;
mod json_last_error_msg;
mod json_validate;
mod json_encode_array_dynamic;
mod json_encode_array_int;
mod json_encode_array_str;
mod json_encode_assoc;
mod json_encode_bool;
mod json_encode_float;
mod json_ftoa;
mod json_integer_tree;
mod json_encode_null;
mod json_encode_enum;
mod json_encode_object;
mod json_encode_str;
mod json_encode_mixed;
mod json_pretty;
mod json_throw_error;
mod match_unhandled;
mod mktime;
mod pcre_to_posix;
mod pcntl;
mod pcntl_data;
mod preg_mark;
mod preg_match;
mod preg_match_all;
mod preg_match_all_capture;
mod preg_match_all_capture_window;
mod preg_replace;
mod preg_replace_callback;
mod preg_split;
mod preg_compiled;
mod preg_error_state;
mod preg_strip;
mod regex_locale;
mod serialize;
mod serialization_hooks;
mod shell_exec;
mod sigpipe;
mod stack_guard;
mod startup_locale;
mod unserialize;
mod strtotime;
mod time;
mod microtime;
mod php_uname;
mod php_binary;

pub(crate) use php_binary::emit_php_binary;

pub(crate) use build_argv::emit_build_argv;
pub(crate) use date::emit_date;
pub(crate) use date_data::emit_date_data;
pub(crate) use checkdate::emit_checkdate;
pub(crate) use getdate::emit_getdate;
pub(crate) use getopt::{
    emit_getopt, getopt_settle_input_regs, GETOPT_ARRAY_TEXT, GETOPT_DEFERRED_THROW,
    GETOPT_LONG_OPTIONS, GETOPT_REST_INDEX,
};
pub(crate) use last_error::{emit_last_error, LAST_ERROR_TEXTS, LAST_ERROR_WORDS};
pub(crate) use process_title::{emit_process_title, emit_process_title_data};
pub(crate) use exec::{emit_exec, emit_exec_data};
pub(crate) use mail::{emit_mail, emit_mail_config_data, emit_mail_data};
pub(crate) use syslog::{
    emit_filter_reset as emit_syslog_filter_reset, emit_syslog, emit_syslog_config_data, emit_syslog_data,
    FILTER as SYSLOG_FILTER,
};
pub(crate) use time_sleep::{
    emit_time_sleep, emit_time_sleep_data, SLEEP_UNTIL_CEILING, SLEEP_UNTIL_PAST, SLEEP_UNTIL_RANGE,
};
pub(crate) use locale_info::{emit_locale_info, emit_locale_info_data};
pub(crate) use process_info::{
    emit_process_info, emit_process_info_data, SCRIPT_GID, SCRIPT_INODE, SCRIPT_MTIME, SCRIPT_UID,
};
pub(crate) use browscap::{
    emit_browscap, emit_browscap_data, DISPLAY_LOG as BROWSCAP_DISPLAY_LOG,
    DISPLAY_STDERR as BROWSCAP_DISPLAY_STDERR, DISPLAY_STDOUT as BROWSCAP_DISPLAY_STDOUT, GET_BROWSER,
    HEADERS as BROWSCAP_HEADERS, STARTUP as BROWSCAP_STARTUP, STARTUP_CAPTURE as BROWSCAP_STARTUP_CAPTURE,
    STARTUP_STATUS as BROWSCAP_STARTUP_STATUS,
};
pub(crate) use highlight::{
    emit_highlight, emit_highlight_data, FLAG_BOX, FLAG_RETURN, HIGHLIGHT, KIND_FILE, KIND_SHOW,
    KIND_SOURCE, KIND_STRIP, RELEASE_FN as HIGHLIGHT_RELEASE_FN, SCAN_FN as HIGHLIGHT_SCAN_FN,
};
pub(crate) use assertions::{
    emit_assertions, emit_assertions_data, BINDING_CURRENT, BINDING_FAILURE, BINDING_STARTUP, DESCRIPTION_STRICT,
    RESOLVE_UNBOUND_ONLY,
};
pub(crate) use ini_config::{emit_ini_config, emit_ini_config_data};
pub(crate) use ini_parse::{emit_ini_parse_data, emit_parse_ini, CORE as PARSE_INI_CORE, FILE as PARSE_INI_FILE};
/// The kinds of the rows of the ini parser's constant table, for the lowering that builds it.
pub(crate) mod ini_parse_env {
    pub(crate) use super::ini_parse::{K_ARRAY, K_BINARY, K_FLOAT, K_STRING};
}
pub(crate) use time_limit::{
    emit_time_limit, emit_time_limit_data, MAX_TIMEOUT_SECONDS, MODE_PROF, MODE_VIRTUAL, TIME_LIMIT_DEFER_HOOK, TIME_LIMIT_WORDS,
};
pub(crate) use shutdown_functions::{emit_shutdown_functions, SHUTDOWN_WORDS};
pub(crate) use tick_functions::{emit_tick_functions, TICK_WORDS};
pub(crate) use hrtime::emit_hrtime;
pub(crate) use localtime::emit_localtime;
pub(crate) use date_default_timezone::emit_date_default_timezone;
pub(crate) use getenv::emit_getenv;
pub(crate) use getenv_all::emit_getenv_all;
pub(crate) use json_data::emit_json_data;
pub(crate) use json_decode::emit_json_decode;
pub(crate) use json_decode_count::emit_json_decode_count;
pub(crate) use json_decode_mixed::emit_json_decode_mixed;
pub(crate) use json_depth::{emit_json_depth_enter, emit_json_depth_exit};
pub(crate) use json_last_error_msg::emit_json_last_error_msg;
pub(crate) use json_validate::emit_json_validate;
pub(crate) use json_encode_array_dynamic::emit_json_encode_array_dynamic;
pub(crate) use json_encode_array_int::emit_json_encode_array_int;
pub(crate) use json_encode_array_str::emit_json_encode_array_str;
pub(crate) use json_encode_assoc::emit_json_encode_assoc;
pub(crate) use json_encode_bool::emit_json_encode_bool;
pub(crate) use json_encode_float::emit_json_encode_float;
pub(crate) use json_ftoa::emit_json_ftoa;
pub(crate) use json_integer_tree::emit_json_integer_tree;
pub(crate) use json_encode_null::emit_json_encode_null;
pub(crate) use json_encode_object::emit_json_encode_object;
pub(crate) use json_encode_str::emit_json_encode_str;
pub(crate) use json_encode_mixed::emit_json_encode_mixed;
pub(crate) use json_pretty::emit_json_pretty_helpers;
pub(crate) use json_throw_error::emit_json_throw_error;
pub(crate) use match_unhandled::emit_match_unhandled;
pub(crate) use sigpipe::emit_ignore_sigpipe;
pub(crate) use stack_guard::{
    emit_stack_limit_init, emit_stack_overflow, STACK_GUARD_RESERVE_BYTES,
    STACK_LIMIT_MAIN_SYMBOL, STACK_LIMIT_SYMBOL,
};
pub(crate) use microtime::emit_microtime;
pub(crate) use microtime::emit_microtime_build_into;
pub(crate) use microtime::emit_microtime_str;
pub(crate) use microtime::emit_microtime_mixed;
pub(crate) use mktime::emit_mktime;
pub(crate) use php_uname::emit_php_uname;
pub(crate) use pcre_to_posix::emit_pcre_to_posix;
pub(crate) use pcntl::{
    emit_pcntl_rusage_array, emit_pcntl_siginfo_array, emit_pcntl_signal_dispatch,
};
pub(crate) use pcntl_data::emit_pcntl_data;
pub(crate) use preg_mark::{emit_preg_capture_mark, emit_preg_mark_data};
pub(crate) use preg_match::emit_preg_match;
pub(crate) use preg_match_all::emit_preg_match_all;
pub(crate) use preg_replace::emit_preg_replace;
pub(crate) use preg_replace_callback::emit_preg_replace_callback;
pub(crate) use preg_split::emit_preg_split;
pub(crate) use preg_compiled::emit_preg_compiled;
pub(crate) use preg_error_state::{
    emit_preg_error_data, emit_preg_last_error_msg, emit_preg_exec_wrapper,
};
pub(crate) use preg_strip::emit_preg_strip;
pub(crate) use regex_locale::emit_prepare_regex_locale;
pub(crate) use serialize::emit_serialize;
pub(crate) use shell_exec::emit_shell_exec;
pub(crate) use startup_locale::{emit_startup_locale, emit_startup_locale_call, C_UTF8_LOCALE_NAME};
pub(crate) use strtotime::emit_strtotime;
pub(crate) use strtotime::emit_strtotime_data;
pub(crate) use strtotime::STRTOTIME_ISO_PAD_BUF_LEN;
pub(crate) use time::emit_time;
pub(crate) use unserialize::emit_unserialize;

#[cfg(test)]
mod json_compatibility_tests;
