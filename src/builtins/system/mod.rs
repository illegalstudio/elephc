//! Purpose:
//! Groups all `system`-area time/date/sleep/env/process/output/define/json/serialize builtin homes
//! into this module so the registry can collect them in one place. Each submodule
//! declares exactly one builtin via `builtin!` and provides its lowering hook (and
//! optional check hook).
//!
//! Called from:
//! - `crate::builtins` (`mod system;` in `src/builtins/mod.rs`).
//!
//! Key details:
//! - Pure-data builtins (no check hook): time, sleep, usleep, checkdate, date, gmdate,
//!   mktime, gmmktime, hrtime, getdate, localtime, date_default_timezone_get/set,
//!   __elephc_mktime_raw, __elephc_gmmktime_raw, __elephc_strtotime_raw,
//!   putenv, http_response_code, header, phpversion, exec, shell_exec, system, passthru,
//!   json_last_error, json_last_error_msg, serialize, preg_match_all, preg_replace.
//! - Check-hook builtins: microtime (literal-dependent return type), strtotime
//!   (returns Union(Int, Bool)), getenv (string hash, string|false or Mixed), php_uname (validates
//!   arg type), define (side-effect: registers constant type), defined (validates literal),
//!   extension_loaded (validates literal; const-folds extension membership),
//!   get_loaded_extensions (validates optional literal flag; const-folds the extension list),
//!   class_attribute_names/class_attribute_args/class_get_attributes (compile-time reflection),
//!   json_encode, json_decode, json_validate, unserialize, preg_match (by-ref `$matches`
//!   variable check), preg_split (element type refined by arg count).
//! - `attr_support` holds shared helpers for the class-attribute builtins.
//! - `json_support` holds shared helpers for the JSON/serialize check hooks.
//! - Add `pub mod <name>;` here for every new system builtin home.

pub mod __elephc_builtin_deprecated;
pub mod __elephc_set_display_errors;
pub mod __elephc_builtin_deprecated_at;
pub mod __elephc_builtin_notice;
pub mod __elephc_builtin_warning;
pub mod __elephc_call_strict_types;
pub mod __elephc_deflate_sync;
pub mod __elephc_headers_sent;
pub mod __elephc_ob_compression_started;
pub mod __elephc_output_start_file;
pub mod __elephc_output_start_line;
pub mod __elephc_str_zero;
pub mod __elephc_tick;
pub mod __elephc_builtin_warning_at;
pub mod __elephc_class_has_constructor;
pub mod __elephc_class_is_abstract;
pub mod __elephc_eval_reflection_class_build;
pub mod __elephc_gmmktime_raw;
pub mod __elephc_initialize_pdo_statement;
pub mod __elephc_invoke_pdo_statement_constructor;
pub mod __elephc_mktime_raw;
pub mod __elephc_new_without_constructor;
pub mod __elephc_opcache_rt_script_field;
pub mod __elephc_opcache_rt_blacklist_entry;
pub mod __elephc_opcache_rt_script_path;
pub mod __elephc_opcache_rt_is_cached;
pub mod __elephc_opcache_rt_discard;
pub mod __elephc_opcache_rt_soft_invalidate;
pub mod __elephc_opcache_rt_compile;
pub mod __elephc_opcache_rt_in_file_cache;
pub mod __elephc_opcache_rt_reset;
pub mod __elephc_opcache_rt_stat;
pub mod __elephc_opcache_rt_swap;
pub mod __elephc_reflection_class_build;
pub mod __elephc_setlocale_query;
pub mod __elephc_setlocale_set;
pub mod __elephc_ini_set_include_path;
pub mod __elephc_assertions_enabled;
pub mod __elephc_ini_assert_get;
pub mod __elephc_ini_assert_set;
pub mod __elephc_ini_highlight_get;
pub mod __elephc_ini_highlight_set;
pub mod __elephc_ini_time_limit_get;
pub mod __elephc_ini_time_limit_set;
pub mod __elephc_set_memory_limit;
pub mod __elephc_pdo_called_class_status;
pub mod __elephc_pdo_statement_class_status;
pub mod __elephc_preg_compile;
pub mod __elephc_preg_free;
pub mod __elephc_preg_match_compiled;
pub mod __elephc_simplexml_warning;
pub mod __elephc_strtotime_raw;
pub mod __elephc_tokenizer_error_location;
pub mod assert;
pub mod assert_options;
pub mod attr_support;
pub mod checkdate;
pub mod chroot;
pub mod class_attribute_args;
pub mod class_attribute_names;
pub mod class_get_attributes;
pub mod cli_get_process_title;
pub mod cli_set_process_title;
pub mod closelog;
pub mod constant;
pub mod core_support;
pub mod date;
pub mod date_default_timezone_get;
pub mod date_default_timezone_set;
pub mod debug_backtrace;
pub mod debug_print_backtrace;
pub mod define;
pub mod defined;
pub mod dl;
pub mod error_clear_last;
pub mod error_get_last;
pub mod error_reporting;
pub mod escapeshellarg;
pub mod escapeshellcmd;
pub mod exec;
pub mod extension_loaded;
pub mod gc_collect_cycles;
pub mod gc_disable;
pub mod gc_enable;
pub mod gc_enabled;
pub mod gc_mem_caches;
pub mod gc_status;
pub mod get_browser;
pub mod get_cfg_var;
pub mod get_current_user;
pub mod get_defined_constants;
pub mod get_defined_functions;
pub mod get_defined_vars;
pub mod get_error_handler;
pub mod get_exception_handler;
pub mod get_extension_funcs;
pub mod get_include_path;
pub mod get_included_files;
pub mod get_loaded_extensions;
pub mod get_mangled_object_vars;
pub mod get_required_files;
pub mod get_resources;
pub mod getdate;
pub mod getenv;
pub mod getlastmod;
pub mod getmygid;
pub mod getmyinode;
pub mod getmypid;
pub mod getmyuid;
pub mod getopt;
pub mod getrusage;
pub mod gmdate;
pub mod gmmktime;
pub mod header;
pub mod header_remove;
pub mod headers_list;
pub mod highlight_file;
pub mod highlight_string;
mod highlight_support;
pub mod hrtime;
pub mod http_response_code;
pub mod ini_parse_quantity;
pub mod json_decode;
pub mod json_encode;
pub mod json_last_error;
pub mod json_last_error_msg;
pub mod json_support;
pub mod json_validate;
pub mod localtime;
pub mod memory_get_allocations;
pub mod memory_get_frees;
pub mod memory_get_peak_usage;
pub mod memory_get_usage;
pub mod memory_reset_peak_usage;
mod memory_support;
pub mod microtime;
pub mod mktime;
pub mod openlog;
pub mod parse_ini_file;
pub mod parse_ini_string;
pub mod passthru;
pub mod pcntl_alarm;
pub mod pcntl_async_signals;
pub mod pcntl_daemon;
pub mod pcntl_exec;
pub mod pcntl_errno;
pub mod pcntl_fork;
pub mod pcntl_get_last_error;
pub mod pcntl_getcpu;
pub mod pcntl_getcpuaffinity;
pub mod pcntl_getpriority;
pub mod pcntl_getqos_class;
mod pcntl_linux_support;
pub mod pcntl_setcpuaffinity;
pub mod pcntl_setns;
pub mod pcntl_setpriority;
pub mod pcntl_setqos_class;
mod pcntl_signal_support;
pub mod pcntl_signal;
pub mod pcntl_signal_dispatch;
pub mod pcntl_signal_get_handler;
pub mod pcntl_sigprocmask;
pub mod pcntl_sigtimedwait;
pub mod pcntl_sigwaitinfo;
pub mod pcntl_strerror;
pub mod pcntl_unshare;
pub mod pcntl_wait;
pub mod pcntl_waitid;
pub mod pcntl_waitpid;
mod pcntl_wait_support;
pub mod pcntl_wexitstatus;
pub mod pcntl_wifcontinued;
pub mod pcntl_wifexited;
pub mod pcntl_wifsignaled;
pub mod pcntl_wifstopped;
pub mod pcntl_wstopsig;
pub mod pcntl_wtermsig;
pub mod php_ini_loaded_file;
pub mod php_ini_scanned_files;
pub mod php_strip_whitespace;
pub mod php_uname;
pub mod phpcredits;
pub mod phpinfo;

/// The prelude helpers a compiled builtin's EIR lowering calls directly.
///
/// `phpinfo()`'s curl section reaches the curl prelude, and `constant()`'s runtime-name
/// path calls the version prelude's dynamic lookup. Neither helper has an AST reference,
/// so the reachability scan must root them from the builtin that owns the edge.
pub(crate) fn prelude_helpers_for(builtin: &str) -> &'static [&'static str] {
    match builtin {
        "phpinfo" => &["__elephc_curl_phpinfo_section"],
        "constant" => &["__elephc_dynamic_constant"],
        _ => &[],
    }
}
pub mod phpversion;
pub mod posix_errno;
pub mod posix_get_last_error;
pub mod posix_geteuid;
pub mod posix_getpgrp;
pub mod posix_getpid;
pub mod posix_isatty;
pub mod posix_kill;
pub mod posix_setpgid;
pub mod posix_setsid;
pub mod posix_strerror;
pub mod preg_last_error;
pub mod preg_last_error_msg;
pub mod preg_match;
pub mod preg_match_all;
pub mod preg_replace;
pub mod preg_split;
pub mod putenv;
pub mod register_shutdown_function;
pub mod register_tick_function;
pub mod restore_error_handler;
pub mod restore_exception_handler;
pub mod serialize;
pub mod set_error_handler;
pub mod set_exception_handler;
pub mod set_include_path;
pub mod set_time_limit;
pub mod shell_exec;
pub mod show_source;
pub mod sleep;
pub mod strtotime;
pub mod sys_getloadavg;
pub mod syslog;
pub mod system;
pub mod time;
pub mod time_nanosleep;
pub mod time_sleep_until;
pub mod trigger_error;
pub mod unregister_tick_function;
pub mod unserialize;
pub mod user_error;
pub mod usleep;
