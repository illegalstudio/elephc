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
mod rt_class_method_names;
mod rt_class_exists;
mod rt_class_relation_lookup;
mod rt_class_relation_probe;
mod rt_constant;
mod rt_defined;
mod rt_enum_exists;
mod rt_hash_from_name_list;
mod rt_interface_exists;
mod rt_member_exists;
mod rt_sorted_name_search;
mod rt_trait_exists;
mod date;
mod date_data;
mod checkdate;
mod date_default_timezone;
mod error_log;
mod getdate;
mod getopt;
mod last_error;
mod assertions;
mod ini_config;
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
mod json_recursion;
mod json_throw_error;
mod match_unhandled;
mod mktime;
mod pcre2_exec_at;
mod pcre_to_posix;
mod preg_compile_warning;
mod pcntl;
pub(crate) use pcntl::PENDING_FLAG_SLOT as PCNTL_PENDING_FLAG_SLOT;
mod pcntl_data;
mod preg_match;
mod preg_match_all;
mod preg_match_all_capture;
mod preg_named_rekey;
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
mod stack_guard;
mod startup_locale;
mod unserialize;
mod unpack_integer_sequence;
mod strtotime;
mod time;
mod microtime;
mod php_uname;
mod php_binary;

pub(crate) use php_binary::emit_php_binary;

pub(crate) use build_argv::emit_build_argv;
pub(crate) use rt_class_method_names::emit_rt_class_method_names;
pub(crate) use rt_class_exists::emit_rt_class_exists;
pub(crate) use rt_class_relation_lookup::emit_rt_class_relation_lookup;
pub(crate) use rt_class_relation_probe::emit_rt_class_relation_probe;
pub(crate) use rt_constant::emit_rt_constant;
pub(crate) use rt_defined::emit_rt_defined;
pub(crate) use rt_enum_exists::emit_rt_enum_exists;
pub(crate) use rt_hash_from_name_list::emit_rt_hash_from_name_list;
pub(crate) use rt_interface_exists::emit_rt_interface_exists;
pub(crate) use rt_member_exists::emit_rt_member_exists;
pub(crate) use rt_sorted_name_search::emit_rt_sorted_name_search;
pub(crate) use rt_trait_exists::emit_rt_trait_exists;
pub(crate) use date::emit_date;
pub(crate) use date_data::emit_date_data;
pub(crate) use checkdate::emit_checkdate;
pub(crate) use getdate::emit_getdate;
pub(crate) use getopt::{emit_getopt, GETOPT_REST_INDEX};
pub(crate) use last_error::{emit_last_error, LAST_ERROR_TEXTS, LAST_ERROR_WORDS};
pub(crate) use assertions::{emit_assertions, emit_assertions_data, DESCRIPTION_STRICT};
pub(crate) use ini_config::{emit_ini_config, emit_ini_config_data};
pub(crate) use time_limit::{
    emit_time_limit, emit_time_limit_data, MAX_TIMEOUT_SECONDS, MODE_PROF, MODE_VIRTUAL, TIME_LIMIT_WORDS,
};
pub(crate) use shutdown_functions::{emit_shutdown_functions, SHUTDOWN_WORDS};
pub(crate) use tick_functions::{emit_tick_functions, TICK_WORDS};
pub(crate) use hrtime::emit_hrtime;
pub(crate) use localtime::emit_localtime;
pub(crate) use date_default_timezone::emit_date_default_timezone;
pub(crate) use error_log::emit_error_log;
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
pub(crate) use json_recursion::emit_json_recursion_helpers;
pub(crate) use json_throw_error::emit_json_throw_error;
pub(crate) use match_unhandled::emit_match_unhandled;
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
pub(crate) use pcre2_exec_at::emit_pcre2_exec_at;
pub(crate) use pcre_to_posix::emit_pcre_to_posix;
pub(crate) use preg_compile_warning::emit_preg_compile_warning;
pub(crate) use pcntl::{
    emit_pcntl_rusage_array, emit_pcntl_siginfo_array, emit_pcntl_signal_dispatch,
};
pub(crate) use pcntl_data::emit_pcntl_data;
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
pub(crate) use unpack_integer_sequence::emit_unpack_integer_sequence;

#[cfg(test)]
mod json_compatibility_tests;
