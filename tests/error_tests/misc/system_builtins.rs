//! Purpose:
//! Integration or regression tests for diagnostic coverage of misc system builtin diagnostics, including undefined constant, define wrong args, define non string name, and PCNTL/POSIX arity and operand types.
//!
//! Called from:
//! - `cargo test` through Rust's test harness.
//!
//! Key details:
//! - Invalid PHP snippets are checked through shared diagnostic helpers for messages, spans, and recovery behavior.

use super::*;

expect_builtin_arity_error!(
    test_error_exit_wrong_args,
    "<?php exit(1, 2);",
    "exit() takes 0 or 1 arguments"
);

expect_builtin_arity_error!(
    test_error_die_wrong_args,
    "<?php die(1, 2);",
    "exit() takes 0 or 1 arguments"
);

expect_builtin_arity_error!(
    test_error_setlocale_wrong_args,
    "<?php setlocale(LC_ALL);",
    "expects at least 2 arguments"
);

expect_builtin_arity_error!(
    test_error_eval_wrong_args,
    "<?php eval();",
    "eval() takes exactly 1 argument"
);

expect_builtin_arity_error!(
    test_error_pcntl_alarm_wrong_args,
    "<?php pcntl_alarm();",
    "pcntl_alarm() takes exactly 1 argument"
);

expect_builtin_arity_error!(
    test_error_pcntl_fork_wrong_args,
    "<?php pcntl_fork(1);",
    "pcntl_fork() takes no arguments"
);

expect_builtin_arity_error!(
    test_error_pcntl_daemon_wrong_args,
    "<?php pcntl_daemon(false, false, false);",
    "pcntl_daemon() takes at most 2 arguments"
);

expect_builtin_arity_error!(
    test_error_posix_setpgid_wrong_args,
    "<?php posix_setpgid(1);",
    "posix_setpgid() takes exactly 2 arguments"
);

expect_builtin_arity_error!(
    test_error_posix_setsid_wrong_args,
    "<?php posix_setsid(1);",
    "posix_setsid() takes no arguments"
);

expect_builtin_arity_error!(
    test_error_posix_kill_wrong_args,
    "<?php posix_kill(1);",
    "posix_kill() takes exactly 2 arguments"
);

expect_builtin_arity_error!(
    test_error_posix_isatty_wrong_args,
    "<?php posix_isatty();",
    "posix_isatty() takes exactly 1 argument"
);

expect_builtin_arity_error!(
    test_error_posix_geteuid_wrong_args,
    "<?php posix_geteuid(1);",
    "posix_geteuid() takes no arguments"
);

expect_builtin_arity_error!(
    test_error_posix_getpgrp_wrong_args,
    "<?php posix_getpgrp(1);",
    "posix_getpgrp() takes no arguments"
);

expect_builtin_arity_error!(
    test_error_posix_get_last_error_wrong_args,
    "<?php posix_get_last_error(1);",
    "posix_get_last_error() takes no arguments"
);

expect_builtin_arity_error!(
    test_error_posix_errno_wrong_args,
    "<?php posix_errno(1);",
    "posix_errno() takes no arguments"
);

expect_builtin_arity_error!(
    test_error_posix_strerror_wrong_args,
    "<?php posix_strerror();",
    "posix_strerror() takes exactly 1 argument"
);

expect_builtin_arity_error!(
    test_error_pcntl_getpriority_wrong_args,
    "<?php pcntl_getpriority(1, 2, 3);",
    "pcntl_getpriority() takes at most 2 arguments"
);

expect_builtin_arity_error!(
    test_error_pcntl_setpriority_wrong_args,
    "<?php pcntl_setpriority();",
    "pcntl_setpriority() takes 1 to 3 arguments"
);

#[cfg(target_os = "macos")]
expect_builtin_arity_error!(
    test_error_pcntl_setqos_class_wrong_args,
    "<?php pcntl_setqos_class(Pcntl\\QosClass::Default, Pcntl\\QosClass::Utility);",
    "pcntl_setqos_class() takes exactly 1 argument"
);

#[cfg(target_os = "macos")]
expect_builtin_arity_error!(
    test_error_pcntl_setqos_class_requires_argument,
    "<?php pcntl_setqos_class();",
    "pcntl_setqos_class() takes exactly 1 argument"
);

/// Verifies Darwin QoS selection accepts only the platform-injected enum type.
#[cfg(target_os = "macos")]
#[test]
fn test_error_pcntl_setqos_class_requires_enum() {
    expect_error(
        "<?php pcntl_setqos_class(1);",
        "pcntl_setqos_class() parameter $qos_class must be of type Pcntl\\QosClass",
    );
}

/// Verifies PCNTL signatures reject non-integer operands before EIR lowering.
#[test]
fn test_error_pcntl_status_requires_int() {
    expect_error(
        "<?php pcntl_wifexited([]);",
        "pcntl_wifexited() argument 1 must be int-compatible",
    );
}

/// Verifies `posix_kill()` rejects non-integer operands through the shared PCNTL validator.
#[test]
fn test_error_posix_kill_requires_int() {
    expect_error(
        "<?php posix_kill([], 0);",
        "posix_kill() argument 1 must be int-compatible",
    );
}

/// Verifies `posix_isatty()` admits only `int|resource`-compatible operands.
#[test]
fn test_error_posix_isatty_rejects_array() {
    expect_error(
        "<?php posix_isatty([]);",
        "posix_isatty() expects parameter 1 to be of type int|resource",
    );
}

/// Verifies `pcntl_wait()` rejects a non-variable status output.
#[test]
fn test_error_pcntl_wait_status_must_be_variable() {
    expect_error(
        "<?php pcntl_wait(0);",
        "pcntl_wait(): Argument #1 ($status) could not be passed by reference",
    );
}

/// Verifies `pcntl_waitpid()` rejects a non-variable resource-usage output.
#[test]
fn test_error_pcntl_waitpid_resource_usage_must_be_variable() {
    expect_error(
        "<?php $status = 0; pcntl_waitpid(1, $status, 0, []);",
        "pcntl_waitpid(): Argument #4 ($resource_usage) could not be passed by reference",
    );
}

/// Verifies `pcntl_waitid()` rejects a non-variable signal-information output.
#[test]
fn test_error_pcntl_waitid_info_must_be_variable() {
    expect_error(
        "<?php pcntl_waitid(P_ALL, null, []);",
        "pcntl_waitid(): Argument #3 ($info) could not be passed by reference",
    );
}

/// Verifies PHP 8.5 `pcntl_waitid()` rejects a non-variable resource-usage output.
#[test]
fn test_error_pcntl_waitid_resource_usage_must_be_variable() {
    expect_error(
        "<?php pcntl_waitid(P_ALL, null, $info, WEXITED, []);",
        "pcntl_waitid(): Argument #5 ($resource_usage) could not be passed by reference",
    );
}

/// Verifies PCNTL signal sets reject values outside PHP's integer-coercible scalar set.
#[test]
fn test_error_pcntl_signal_mask_rejects_non_scalar_values() {
    expect_error(
        "<?php pcntl_sigprocmask(SIG_BLOCK, [[SIGUSR1]]);",
        "pcntl_sigprocmask() parameter $signals must be an array of integer-coercible scalar values",
    );
}

/// Rejects integer signal handlers other than PHP's two disposition constants.
#[test]
fn test_error_pcntl_signal_rejects_invalid_integer_handler() {
    expect_error(
        "<?php pcntl_signal(SIGUSR1, 2);",
        "pcntl_signal() integer handler must be SIG_DFL (0) or SIG_IGN (1)",
    );
}

/// Verifies `pcntl_exec()` rejects a non-array argv operand.
#[test]
fn test_error_pcntl_exec_requires_argument_array() {
    expect_error(
        "<?php pcntl_exec('/bin/echo', 'value');",
        "pcntl_exec() parameter $args must be an array",
    );
}

/// Verifies `pcntl_exec()` rejects array values that PHP cannot coerce to strings.
#[test]
fn test_error_pcntl_exec_requires_string_array_values() {
    expect_error(
        "<?php pcntl_exec('/bin/echo', [fn() => 1]);",
        "pcntl_exec() array values must be coercible to string",
    );
}

/// Verifies the prior-mask output is a writable variable.
#[test]
fn test_error_pcntl_signal_mask_output_must_be_variable() {
    expect_error(
        "<?php pcntl_sigprocmask(SIG_BLOCK, [SIGUSR1], []);",
        "pcntl_sigprocmask(): Argument #3 ($old_signals) could not be passed by reference",
    );
}

/// Verifies Linux synchronous signal info is written only through a variable.
#[cfg(target_os = "linux")]
#[test]
fn test_error_pcntl_signal_wait_info_must_be_variable() {
    expect_error(
        "<?php pcntl_sigwaitinfo([SIGUSR1], []);",
        "pcntl_sigwaitinfo(): Argument #2 ($info) could not be passed by reference",
    );
}

/// Verifies Linux timed waits reject the default zero-duration timeout.
#[cfg(target_os = "linux")]
#[test]
fn test_error_pcntl_timed_signal_wait_requires_positive_timeout() {
    expect_error(
        "<?php pcntl_sigtimedwait([SIGUSR1]);",
        "pcntl_sigtimedwait() requires a positive seconds or nanoseconds timeout",
    );
}

/// Verifies Linux CPU affinity requires the optional-looking mask parameter.
#[cfg(target_os = "linux")]
#[test]
fn test_error_pcntl_setcpuaffinity_requires_cpu_ids() {
    expect_error(
        "<?php pcntl_setcpuaffinity();",
        "pcntl_setcpuaffinity() parameter $cpu_ids must not be empty",
    );
}

/// Verifies Linux CPU affinity rejects non-integer indexed-array storage.
#[cfg(target_os = "linux")]
#[test]
fn test_error_pcntl_setcpuaffinity_requires_integer_array() {
    expect_error(
        "<?php pcntl_setcpuaffinity(cpu_ids: ['zero']);",
        "pcntl_setcpuaffinity() parameter $cpu_ids must be an indexed integer array",
    );
}

/// Verifies an eval barrier allows later reads of variables that eval may create dynamically.
#[test]
fn test_eval_barrier_allows_dynamic_variable_read() {
    check_source("<?php eval('$created = 1;'); echo $created;")
        .expect("eval-created variable reads after the barrier should type-check");
}

/// Verifies an eval barrier allows later calls to functions that eval may declare dynamically.
#[test]
fn test_eval_barrier_allows_dynamic_function_call() {
    check_source("<?php eval('function dyn_eval_error_test() { return 1; }'); echo dyn_eval_error_test();")
        .expect("eval-declared function calls after the barrier should type-check");
}

/// Verifies eval keeps a pre-barrier undefined-variable read on PHP 8's runtime-warning path.
#[test]
fn test_eval_barrier_keeps_prior_undefined_variable_runtime_warning() {
    expect_no_error("<?php echo $created; eval('$created = 1;');");
}

/// Verifies that referencing an undefined constant produces the expected "Undefined constant" error.
#[test]
fn test_error_undefined_constant() {
    expect_error("<?php echo UNDEFINED_CONST;", "Undefined constant");
}

/// Verifies that `define()` with a single argument (missing value) yields a wrong-args diagnostic.
#[test]
fn test_error_define_wrong_args() {
    expect_error("<?php define(\"X\");", "define() takes 2 or 3 arguments");
}

/// Verifies that `define()` with a non-string first argument (int name) yields a non-string-name error.
#[test]
fn test_error_define_non_string_name() {
    expect_error(
        "<?php define(42, 100);",
        "define() first argument must be a string literal",
    );
}

/// Verifies that `defined()` requires exactly one argument.
#[test]
fn test_error_defined_wrong_args() {
    expect_error("<?php defined();", "defined() takes exactly 1 argument");
}

/// Verifies that `defined()` requires a string literal in AOT mode.
#[test]
fn test_error_defined_non_literal_name() {
    expect_error(
        "<?php $name = \"PHP_OS\"; defined($name);",
        "defined() first argument must be a string literal in AOT mode",
    );
}

// -- List unpack errors --

/// Verifies that `time()` with any arguments yields a no-args diagnostic.
#[test]
fn test_error_time_wrong_args() {
    expect_error("<?php time(1);", "time() takes no arguments");
}

/// Verifies that `getmypid()` with any arguments yields a no-args diagnostic (issue #860).
#[test]
fn test_error_getmypid_wrong_args() {
    expect_error("<?php getmypid(1);", "getmypid() takes no arguments");
}

/// Verifies that `microtime()` with two arguments yields a wrong-args diagnostic.
#[test]
fn test_error_microtime_wrong_args() {
    expect_error(
        "<?php microtime(1, 2);",
        "microtime() takes 0 or 1 arguments",
    );
}

/// Verifies `phpinfo()` uses PHP's `expects at most` wording with the received count.
#[test]
fn test_error_phpinfo_wrong_args() {
    expect_error(
        "<?php phpinfo(1, 2);",
        "phpinfo() expects at most 1 argument, 2 given",
    );
}

/// Verifies that `sleep()` with no arguments yields a wrong-args diagnostic.
#[test]
fn test_error_sleep_wrong_args() {
    expect_error("<?php sleep();", "sleep() takes exactly 1 argument");
}

/// Verifies that `usleep()` with no arguments yields a wrong-args diagnostic.
#[test]
fn test_error_usleep_wrong_args() {
    expect_error("<?php usleep();", "usleep() takes exactly 1 argument");
}

/// Verifies that `getenv()` with more than two arguments yields a wrong-args diagnostic.
#[test]
fn test_error_getenv_wrong_args() {
    // `getenv()` with no argument is VALID PHP — it answers the whole
    // environment — so the diagnostic moved to the other end of the range.
    expect_error("<?php getenv(\"a\", \"b\", \"c\");", "getenv() takes at most 2 arguments");
}

/// Verifies that `putenv()` with no arguments yields a wrong-args diagnostic.
#[test]
fn test_error_putenv_wrong_args() {
    expect_error("<?php putenv();", "putenv() takes exactly 1 argument");
}

/// Verifies that `phpversion()` with any arguments yields a no-args diagnostic.
#[test]
fn test_error_phpversion_wrong_args() {
    // `phpversion()` takes an optional `?string $extension`, so a non-string argument is
    // now a TYPE diagnostic rather than an arity one. Documented divergence, shared with
    // `extension_loaded()`: reference PHP coerces `phpversion(1)` to the string `"1"` and
    // returns `false` for the unknown extension, while elephc rejects it because the
    // lowering has no runtime int-to-string conversion on that path.
    expect_error(
        "<?php phpversion(1);",
        "phpversion() extension argument must be string",
    );
}

/// Verifies `get_loaded_extensions()` rejects more than its optional flag argument.
#[test]
fn test_error_get_loaded_extensions_wrong_args() {
    expect_error(
        "<?php get_loaded_extensions(false, true);",
        "get_loaded_extensions() takes at most 1 argument",
    );
}

/// Verifies `hrtime()` rejects more than its optional numeric-format flag.
#[test]
fn test_error_hrtime_wrong_args() {
    expect_error(
        "<?php hrtime(false, true);",
        "hrtime() takes at most 1 argument",
    );
}

/// Verifies `header()` requires between one and three arguments.
#[test]
fn test_error_header_wrong_args() {
    expect_error("<?php header();", "header() takes 1 to 3 arguments");
}

/// Verifies `http_response_code()` rejects more than one optional status code.
#[test]
fn test_error_http_response_code_wrong_args() {
    expect_error(
        "<?php http_response_code(200, 201);",
        "http_response_code() takes 0 or 1 arguments",
    );
}

/// Verifies that `php_uname()` with two arguments yields a wrong-args diagnostic.
#[test]
fn test_error_php_uname_wrong_args() {
    expect_error(
        "<?php php_uname(1, 2);",
        "php_uname() takes 0 or 1 arguments",
    );
}

/// Verifies that `php_uname()` with a non-string mode argument yields a wrong-type diagnostic.
#[test]
fn test_error_php_uname_wrong_type() {
    expect_error("<?php php_uname(1);", "php_uname() argument must be string");
}

/// Verifies that `exec()` with no arguments yields a wrong-args diagnostic.
#[test]
fn test_error_exec_wrong_args() {
    expect_error("<?php exec();", "exec() takes exactly 1 argument");
}

/// Verifies that `shell_exec()` with no arguments yields a wrong-args diagnostic.
#[test]
fn test_error_shell_exec_wrong_args() {
    expect_error(
        "<?php shell_exec();",
        "shell_exec() takes exactly 1 argument",
    );
}

/// Verifies that `system()` with no arguments yields a wrong-args diagnostic.
#[test]
fn test_error_system_wrong_args() {
    expect_error("<?php system();", "system() takes exactly 1 argument");
}

/// Verifies that `passthru()` with no arguments yields a wrong-args diagnostic.
#[test]
fn test_error_passthru_wrong_args() {
    expect_error("<?php passthru();", "passthru() takes exactly 1 argument");
}

// -- Global/Static parse errors --

/// Verifies that `date()` with no arguments yields a wrong-args diagnostic.
#[test]
fn test_error_date_no_args() {
    expect_error("<?php date();", "date() takes 1 or 2 arguments");
}

/// Verifies that `gmdate()` with no arguments yields a wrong-args diagnostic naming `gmdate`.
#[test]
fn test_error_gmdate_no_args() {
    expect_error("<?php gmdate();", "gmdate() takes 1 or 2 arguments");
}

/// Verifies that `gmdate()` with three arguments yields a wrong-args diagnostic.
#[test]
fn test_error_gmdate_too_many_args() {
    expect_error(
        "<?php gmdate(\"Y\", 0, 1);",
        "gmdate() takes 1 or 2 arguments",
    );
}

/// Verifies `mktime()` arity: PHP 8.0+ accepts 0–6 arguments (omitted ones default to the
/// corresponding current-time component via the procedural-alias desugar), so seven arguments is
/// out of range and yields the fixed-arity diagnostic.
#[test]
fn test_error_mktime_wrong_args() {
    expect_error(
        "<?php mktime(1, 2, 3, 4, 5, 6, 7);",
        "mktime() takes exactly 6 arguments",
    );
}

/// Verifies that `gmmktime()` rejects more than six arguments, mirroring `mktime()`.
#[test]
fn test_error_gmmktime_wrong_args() {
    expect_error(
        "<?php gmmktime(1, 2, 3, 4, 5, 6, 7);",
        "gmmktime() takes exactly 6 arguments",
    );
}

/// Verifies that `getdate()` rejects a second argument (it accepts at most one).
#[test]
fn test_error_getdate_wrong_args() {
    expect_error(
        "<?php getdate(1, 2);",
        "getdate() takes at most 1 argument",
    );
}

/// Verifies that `localtime()` rejects a third argument (it accepts at most two).
#[test]
fn test_error_localtime_wrong_args() {
    expect_error(
        "<?php localtime(1, true, 3);",
        "localtime() takes at most 2 arguments",
    );
}

/// Verifies that `date_default_timezone_get()` rejects any argument.
#[test]
fn test_error_date_default_timezone_get_wrong_args() {
    expect_error(
        "<?php date_default_timezone_get(\"x\");",
        "date_default_timezone_get() takes no arguments",
    );
}

/// Verifies that `date_default_timezone_set()` requires exactly one argument.
#[test]
fn test_error_date_default_timezone_set_wrong_args() {
    expect_error(
        "<?php date_default_timezone_set();",
        "date_default_timezone_set() takes exactly 1 argument",
    );
}

/// Verifies that `strtotime()` with no arguments yields a wrong-args diagnostic.
#[test]
fn test_error_strtotime_no_args() {
    expect_error("<?php strtotime();", "strtotime() takes 1 or 2 arguments");
}

/// Verifies that `strtotime()` with three arguments yields a wrong-args diagnostic
/// (the optional `baseTimestamp` is the only second argument).
#[test]
fn test_error_strtotime_too_many_args() {
    expect_error(
        "<?php strtotime(\"now\", 0, 1);",
        "strtotime() takes 1 or 2 arguments",
    );
}

/// Verifies that `checkdate()` with two arguments yields a wrong-args diagnostic
/// (it requires exactly month, day, and year).
#[test]
fn test_error_checkdate_wrong_args() {
    expect_error(
        "<?php checkdate(1, 2);",
        "checkdate() takes exactly 3 arguments",
    );
}

// -- date/time alias arity diagnostics --
// Procedural date/time aliases are desugared by the name resolver only at their supported
// arities. A wrong-arity call must report a precise arity error (matching `function_exists()`,
// which recognizes these names) rather than the misleading "Undefined function". Each test below
// covers a distinct message shape produced by the checker's alias-arity diagnostic.

/// `idate()` accepts 1 or 2 arguments; a zero-arg call reports the "N or M" message shape.
#[test]
fn test_error_idate_too_few_args() {
    expect_error("<?php idate();", "idate() takes 1 or 2 arguments");
}

/// A date alias called with too MANY arguments is diagnosed by arity, not as undefined.
#[test]
fn test_error_idate_too_many_args() {
    expect_error("<?php idate(\"Y\", 0, 1);", "idate() takes 1 or 2 arguments");
}

/// `gregoriantojd()` requires exactly 3 arguments (the "exactly N" message shape).
#[test]
fn test_error_gregoriantojd_wrong_args() {
    expect_error(
        "<?php gregoriantojd(1, 2);",
        "gregoriantojd() takes exactly 3 arguments",
    );
}

/// `jdtogregorian()` requires exactly 1 argument (singular wording in the message).
#[test]
fn test_error_jdtogregorian_wrong_args() {
    expect_error(
        "<?php jdtogregorian();",
        "jdtogregorian() takes exactly 1 argument",
    );
}

/// `easter_date()` accepts 0 to 2 arguments (the "N to M" message shape).
#[test]
fn test_error_easter_date_too_many_args() {
    expect_error(
        "<?php easter_date(1, 2, 3);",
        "easter_date() takes 0 to 2 arguments",
    );
}

/// `date_sunrise()` accepts 1 to 6 arguments; a zero-arg call reports the wide "N to M" range.
#[test]
fn test_error_date_sunrise_too_few_args() {
    expect_error(
        "<?php date_sunrise();",
        "date_sunrise() takes 1 to 6 arguments",
    );
}

/// `timezone_version_get()` takes no arguments (the "exactly 0" message shape).
#[test]
fn test_error_timezone_version_get_wrong_args() {
    expect_error(
        "<?php timezone_version_get(1);",
        "timezone_version_get() takes exactly 0 arguments",
    );
}

// -- JSON error tests --

/// Verifies that `json_encode()` with no arguments yields a wrong-args diagnostic.
#[test]
fn test_error_json_encode_no_args() {
    expect_error(
        "<?php json_encode();",
        "json_encode() takes 1 to 3 arguments",
    );
}

/// Verifies that `json_decode()` with no arguments yields a wrong-args diagnostic.
#[test]
fn test_error_json_decode_no_args() {
    expect_error(
        "<?php json_decode();",
        "json_decode() takes 1 to 4 arguments",
    );
}

/// Verifies that `json_validate()` with no arguments yields a wrong-args diagnostic.
#[test]
fn test_error_json_validate_no_args() {
    expect_error(
        "<?php json_validate();",
        "json_validate() takes 1 to 3 arguments",
    );
}

/// Verifies that `json_last_error()` with arguments yields a no-args diagnostic.
#[test]
fn test_error_json_last_error_with_args() {
    expect_error(
        "<?php json_last_error(1);",
        "json_last_error() takes no arguments",
    );
}

/// Verifies that `json_last_error_msg()` with arguments yields a no-args diagnostic.
#[test]
fn test_error_json_last_error_msg_with_args() {
    expect_error(
        "<?php json_last_error_msg(1);",
        "json_last_error_msg() takes no arguments",
    );
}

// -- Regex error tests --

/// Verifies that `preg_match()` with no arguments yields a wrong-args diagnostic.
#[test]
fn test_error_preg_match_no_args() {
    expect_error(
        "<?php preg_match();",
        "preg_match() takes 2 to 5 arguments",
    );
}

/// Verifies that `preg_match()` with only the pattern argument yields a wrong-args diagnostic.
#[test]
fn test_error_preg_match_one_arg() {
    expect_error(
        r#"<?php preg_match("/test/");"#,
        "preg_match() takes 2 to 5 arguments",
    );
}

/// Verifies that `preg_match()` rejects non-variable output arguments for `$matches`.
#[test]
fn test_error_preg_match_matches_must_be_variable() {
    expect_error(
        r#"<?php preg_match("/test/", "test", []);"#,
        "preg_match(): Argument #3 ($matches) could not be passed by reference",
    );
}

/// Verifies that `preg_match()` rejects arguments beyond the `$offset` parameter.
#[test]
fn test_error_preg_match_six_args() {
    expect_error(
        r#"<?php preg_match("/test/", "test", $matches, 0, 0, 0);"#,
        "preg_match() takes 2 to 5 arguments",
    );
}

/// Verifies that `preg_match_all()` with no arguments yields a wrong-args diagnostic.
#[test]
fn test_error_preg_match_all_no_args() {
    expect_error(
        "<?php preg_match_all();",
        "preg_match_all() takes 2 to 5 arguments",
    );
}

/// Verifies that `preg_match_all()` rejects arguments beyond the `$offset` parameter.
#[test]
fn test_error_preg_match_all_six_args() {
    expect_error(
        r#"<?php preg_match_all("/test/", "test", $matches, 0, 0, 0);"#,
        "preg_match_all() takes 2 to 5 arguments",
    );
}

/// Verifies that `preg_match_all()` rejects non-variable output arguments for `$matches`.
#[test]
fn test_error_preg_match_all_matches_must_be_variable() {
    expect_error(
        r#"<?php preg_match_all("/test/", "test", []);"#,
        "preg_match_all(): Argument #3 ($matches) could not be passed by reference",
    );
}

/// Unsupported non-local output lvalues fail explicitly after named-argument normalization.
#[test]
fn test_error_preg_match_all_nonlocal_captures() {
    for source in [
        r#"<?php $rows = []; preg_match_all('/a/', 'a', $rows[0]);"#,
        r#"<?php class Box { public array $matches = []; } $box = new Box(); preg_match_all('/a/', 'a', $box->matches);"#,
        r#"<?php class Box { public static array $matches = []; } preg_match_all('/a/', 'a', Box::$matches);"#,
        r#"<?php $rows = []; \PrEg_MaTcH_AlL(matches: $rows[0], subject: 'a', pattern: '/a/');"#,
    ] {
        expect_error(source, "preg_match_all(): non-local $matches destinations are not supported");
    }
}

/// Verifies that `preg_replace()` with only two arguments yields a wrong-args diagnostic.
#[test]
fn test_error_preg_replace_wrong_args() {
    expect_error(
        r#"<?php preg_replace("/a/", "b");"#,
        "preg_replace() takes exactly 3 arguments",
    );
}

/// Verifies that `preg_replace_callback()` with only two arguments yields a wrong-args diagnostic.
#[test]
fn test_error_preg_replace_callback_wrong_args() {
    expect_error(
        r#"<?php preg_replace_callback("/a/", function($matches) { return $matches[0]; });"#,
        "preg_replace_callback() takes exactly 3 arguments",
    );
}

/// Verifies that `preg_split()` with no arguments yields a wrong-args diagnostic.
#[test]
fn test_error_preg_split_no_args() {
    expect_error(
        "<?php preg_split();",
        "preg_split() takes between 2 and 4 arguments",
    );
}

expect_builtin_arity_error!(
    test_error_preg_last_error_wrong_args,
    "<?php preg_last_error(1);",
    "preg_last_error() takes no arguments"
);

expect_builtin_arity_error!(
    test_error_preg_last_error_msg_wrong_args,
    "<?php preg_last_error_msg(1);",
    "preg_last_error_msg() takes no arguments"
);

/// `preg_grep()` takes a pattern, an array and optional flags: fewer than two or more than
/// three arguments is rejected, as php's `ArgumentCountError` does at runtime.
#[test]
fn test_error_preg_grep_wrong_args() {
    for source in [
        "<?php preg_grep();",
        r#"<?php preg_grep("/a/");"#,
        r#"<?php preg_grep("/a/", [], 0, 1);"#,
    ] {
        expect_error(source, "Function 'preg_grep' expects 2 to 3 arguments");
    }
}

/// `preg_grep()` parameters keep their declared types: php throws `TypeError` for an array
/// pattern, a string subject list and non-numeric flags.
#[test]
fn test_error_preg_grep_wrong_types() {
    expect_error(
        r#"<?php preg_grep([], []);"#,
        "Function 'preg_grep' parameter $pattern expects string",
    );
    expect_error(
        r#"<?php preg_grep("/a/", "x");"#,
        "Function 'preg_grep' parameter $array expects array<mixed>, got string",
    );
    expect_error(
        r#"<?php preg_grep("/a/", [], "x");"#,
        "Function 'preg_grep' parameter $flags expects int, got string",
    );
}

// -- Hex literal errors --

/// Verifies that concatenating an undefined constant with a string path inside `require` produces a
/// diagnostic that references the undefined constant name.
#[test]
fn test_include_path_with_undefined_const_errors() {
    let err = resolver_error("<?php require UNDEFINED . '/x.php';");
    assert!(
        err.message.contains("UNDEFINED"),
        "message should reference the undefined constant: {}",
        err.message
    );
}

/// serialize() requires exactly one argument.
#[test]
fn test_error_serialize_wrong_args() {
    expect_error("<?php serialize();", "serialize() takes exactly 1 argument");
}

/// unserialize() accepts one or two arguments.
#[test]
fn test_error_unserialize_wrong_args() {
    expect_error("<?php unserialize();", "unserialize() takes 1 or 2 arguments");
}

/// unserialize()'s data argument must be string-compatible.
#[test]
fn test_error_unserialize_non_string_data() {
    expect_error(
        "<?php unserialize([1, 2]);",
        "unserialize() data argument must be string-compatible",
    );
}

/// Verifies `constant()` rejects an unknown constant at compile time.
///
/// Reference PHP raises `Error: Undefined constant "NOPE"` at runtime; an AOT binary has no
/// constant table to look the name up in, so the diagnostic moves to compile time.
#[test]
fn test_error_constant_undefined_name() {
    expect_error("<?php echo constant(\"NOPE\");", "Undefined constant: NOPE");
}

/// Verifies `constant()` rejects a class-constant name.
#[test]
fn test_error_constant_class_constant_name() {
    expect_error(
        "<?php class K { const A = 1; } echo constant(\"K::A\");",
        "constant() class constants are not supported",
    );
}

/// Verifies `constant()` rejects a missing argument.
#[test]
fn test_error_constant_wrong_args() {
    expect_error("<?php echo constant();", "constant() takes exactly 1 argument");
}

/// Verifies `constant()` rejects excess positional arguments.
#[test]
fn test_error_constant_too_many_args() {
    expect_error(
        "<?php echo constant(\"PHP_EOL\", \"x\");",
        "constant() takes exactly 1 argument",
    );
}

/// Verifies Core GC builtins reject arguments through the shared zero-arity contract.
#[test]
fn test_error_gc_status_wrong_args() {
    expect_error(
        "<?php gc_status(1);",
        "gc_status() takes no arguments",
    );
}

/// Verifies every remaining Core parity builtin rejects excess or missing arguments.
#[test]
fn test_error_core_parity_builtin_arity_contracts() {
    let cases = [
        (
            "<?php debug_backtrace(0, 0, 0);",
            "debug_backtrace() takes at most 2 arguments",
        ),
        (
            "<?php debug_print_backtrace(0, 0, 0);",
            "debug_print_backtrace() takes at most 2 arguments",
        ),
        (
            "<?php error_reporting(1, 2);",
            "error_reporting() takes at most 1 argument",
        ),
        (
            "<?php gc_collect_cycles(1);",
            "gc_collect_cycles() takes no arguments",
        ),
        ("<?php gc_disable(1);", "gc_disable() takes no arguments"),
        ("<?php gc_enable(1);", "gc_enable() takes no arguments"),
        ("<?php gc_enabled(1);", "gc_enabled() takes no arguments"),
        (
            "<?php gc_mem_caches(1);",
            "gc_mem_caches() takes no arguments",
        ),
        (
            "<?php memory_get_usage(true, true);",
            "memory_get_usage() takes at most 1 argument",
        ),
        (
            "<?php memory_get_peak_usage(true, true);",
            "memory_get_peak_usage() takes at most 1 argument",
        ),
        (
            "<?php memory_reset_peak_usage(1);",
            "memory_reset_peak_usage() takes no arguments",
        ),
        (
            "<?php get_called_class(1);",
            "get_called_class() takes no arguments",
        ),
        (
            "<?php get_class_methods();",
            "get_class_methods() takes exactly 1 argument",
        ),
        (
            "<?php get_class_vars();",
            "get_class_vars() takes exactly 1 argument",
        ),
        (
            "<?php get_defined_constants(false, true);",
            "get_defined_constants() takes at most 1 argument",
        ),
        (
            "<?php get_defined_functions(false, true);",
            "get_defined_functions() takes at most 1 argument",
        ),
        (
            "<?php get_defined_vars(1);",
            "get_defined_vars() takes no arguments",
        ),
        (
            "<?php get_error_handler(1);",
            "get_error_handler() takes no arguments",
        ),
        (
            "<?php get_exception_handler(null);",
            "get_exception_handler() takes no arguments",
        ),
        (
            "<?php get_extension_funcs();",
            "get_extension_funcs() takes exactly 1 argument",
        ),
        (
            "<?php get_included_files(1);",
            "get_included_files() takes no arguments",
        ),
        (
            "<?php get_mangled_object_vars();",
            "get_mangled_object_vars() takes exactly 1 argument",
        ),
        (
            "<?php get_required_files(1);",
            "get_required_files() takes no arguments",
        ),
        (
            "<?php get_resources(null, null);",
            "get_resources() takes at most 1 argument",
        ),
        (
            "<?php restore_error_handler(1);",
            "restore_error_handler() takes no arguments",
        ),
        (
            "<?php restore_exception_handler(1);",
            "restore_exception_handler() takes no arguments",
        ),
        (
            "<?php set_error_handler();",
            "set_error_handler() takes 1 or 2 arguments",
        ),
        (
            "<?php set_exception_handler();",
            "set_exception_handler() takes exactly 1 argument",
        ),
        (
            "<?php trigger_error();",
            "trigger_error() takes 1 or 2 arguments",
        ),
        (
            "<?php user_error();",
            "user_error() takes 1 or 2 arguments",
        ),
    ];
    for (source, expected) in cases {
        expect_error(source, expected);
    }
}

/// Verifies PHP's scope-introspection builtin cannot be invoked through first-class syntax.
#[test]
fn test_error_get_defined_vars_first_class_callable() {
    expect_error(
        "<?php function inspect_scope() { $callback = get_defined_vars(...); return $callback(); }",
        "Cannot call get_defined_vars() dynamically",
    );
}

/// Frozen native scalar reference layouts cannot silently receive boxed capture arrays.
#[test]
fn test_error_regex_capture_retyping_raw_reference_payload() {
    for (ty, value) in [("int", "7"), ("bool", "true"), ("float", "1.5"), ("string", "'old'")] {
        for builtin in ["preg_match", "preg_match_all"] {
            expect_error(&format!("<?php function capture({ty} &$matches): void {{ {builtin}('/a/', 'a', $matches); }} $value = {value}; capture($value);"),
                "regex capture output cannot retype a native reference");
        }
    }
}

expect_builtin_arity_error!(
    test_error_proc_open_wrong_args,
    "<?php proc_open('true', []);",
    "proc_open() takes 3 to 6 arguments"
);

expect_builtin_arity_error!(
    test_error_proc_close_wrong_args,
    "<?php proc_close();",
    "proc_close() takes exactly 1 argument"
);

expect_builtin_arity_error!(
    test_error_proc_get_status_wrong_args,
    "<?php proc_get_status();",
    "proc_get_status() takes exactly 1 argument"
);

expect_builtin_arity_error!(
    test_error_proc_nice_wrong_args,
    "<?php proc_nice();",
    "proc_nice() takes exactly 1 argument"
);

expect_builtin_arity_error!(
    test_error_proc_terminate_wrong_args,
    "<?php proc_terminate();",
    "proc_terminate() takes 1 or 2 arguments"
);

/// Verifies `proc_open()` needs a plain variable for its write-only `$pipes` output.
#[test]
fn test_error_proc_open_pipes_must_be_variable() {
    expect_error(
        "<?php $all = []; proc_open('true', [], $all[0]);",
        "proc_open() parameter $pipes must be passed a variable",
    );
}

/// Runs the frontend at `version` and returns the first error message, if any.
fn error_at(version: elephc::php_version::PhpVersion, source: &str) -> Option<String> {
    elephc::codegen::set_compile_profile(version, false);
    let result = check_source(source);
    elephc::codegen::set_compile_profile(elephc::php_version::PhpVersion::default(), false);
    result.err()
}

/// PHP 8.6 rejects literal NUL bytes in getenv()/putenv() names.
#[test]
fn test_php86_getenv_putenv_nul_value_error() {
    use elephc::php_version::PhpVersion;

    for (source, message) in [
        (
            "<?php getenv(\"A\\0\");",
            "getenv(): Argument #1 ($name) must not contain any null bytes",
        ),
        (
            "<?php putenv(\"A\\0\");",
            "putenv(): Argument #1 ($assignment) must not contain any null bytes",
        ),
    ] {
        let error = error_at(PhpVersion::Php86, source).expect("PHP 8.6 must reject the NUL name");
        assert!(error.contains(message), "{error}");
        assert!(
            error_at(PhpVersion::Php85, source).is_none(),
            "PHP 8.5 must accept: {source}"
        );
    }
}

/// PHP 8.6 adds sleep()/usleep() range validation and linkinfo()'s empty-path check.
#[test]
fn test_php86_sleep_usleep_range_and_linkinfo_empty() {
    use elephc::php_version::PhpVersion;

    for (source, message) in [
        (
            "<?php sleep(-1);",
            "sleep(): Argument #1 ($seconds) must be between 0 and 4294967295",
        ),
        (
            "<?php usleep(4294967296);",
            "usleep(): Argument #1 ($microseconds) must be between 0 and 4294967295",
        ),
        (
            "<?php linkinfo('');",
            "linkinfo(): Argument #1 ($path) cannot be empty",
        ),
    ] {
        let error = error_at(PhpVersion::Php86, source).expect("PHP 8.6 must reject the value");
        assert!(error.contains(message), "{error}");
        assert!(
            error_at(PhpVersion::Php85, source).is_none(),
            "PHP 8.5 must accept: {source}"
        );
    }
}

/// PHP 8.6 validates scandir()'s sort flag and rejects an empty directory.
#[test]
fn test_php86_scandir_flag_and_empty_directory() {
    use elephc::php_version::PhpVersion;

    for (source, message) in [
        (
            "<?php scandir('/tmp', 99);",
            "scandir(): Argument #2 ($flags) must be one of the SCANDIR_SORT_ASCENDING, SCANDIR_SORT_DESCENDING, or SCANDIR_SORT_NONE constants",
        ),
        (
            "<?php scandir('');",
            "scandir(): Argument #1 ($directory) cannot be empty",
        ),
    ] {
        let error = error_at(PhpVersion::Php86, source).expect("PHP 8.6 must reject");
        assert!(error.contains(message), "{error}");
        assert!(
            error_at(PhpVersion::Php85, source).is_none(),
            "PHP 8.5 must accept: {source}"
        );
    }
}

/// PHP 8.6 validates pathinfo()'s flag value and rejects combined single flags.
#[test]
fn test_php86_pathinfo_invalid_flags() {
    use elephc::php_version::PhpVersion;

    for (source, message) in [
        (
            "<?php pathinfo('/a/b', 99);",
            "pathinfo(): Argument #2 ($flags) must be one of the PATHINFO_* constants",
        ),
        (
            "<?php pathinfo('/a/b', 3);",
            "pathinfo(): Argument #2 ($flags) must be only one of the PATHINFO_* constants",
        ),
    ] {
        let error = error_at(PhpVersion::Php86, source).expect("PHP 8.6 must reject");
        assert!(error.contains(message), "{error}");
        assert!(
            error_at(PhpVersion::Php85, source).is_none(),
            "PHP 8.5 must accept: {source}"
        );
    }
}

/// PHP 8.6 rejects NUL bytes in the file metadata predicates' path argument.
#[test]
fn test_php86_file_metadata_nul_paths() {
    use elephc::php_version::PhpVersion;

    for function in ["filesize", "file_exists", "is_file", "stat", "lstat", "fileperms"] {
        let source = format!("<?php {function}(\"a\\0\");");
        let error = error_at(PhpVersion::Php86, &source).expect("PHP 8.6 must reject the NUL path");
        assert!(
            error.contains(&format!(
                "{function}(): Argument #1 ($filename) must not contain any null bytes"
            )),
            "{error}"
        );
        assert!(
            error_at(PhpVersion::Php85, &source).is_none(),
            "PHP 8.5 must accept: {source}"
        );
    }
}

/// PHP 8.6 lets pcntl_signal's $restart_syscalls accept null and validates pcntl_exec lists.
#[test]
fn test_php86_pcntl_signal_null_and_exec_list() {
    use elephc::php_version::PhpVersion;

    // The signature fix: null is accepted at 8.6 and rejected by the old 8.5 contract.
    // The declared signature is shared across profiles; the 8.6 fix aligns it with the
    // runtime accepting null, so both profiles now type-check the call.
    assert!(
        error_at(PhpVersion::Php86, "<?php pcntl_signal(15, 0, null);").is_none(),
        "PHP 8.6 must accept a null $restart_syscalls"
    );

    for (source, message) in [
        (
            "<?php pcntl_exec('/bin/true', ['a' => 'b']);",
            "pcntl_exec(): Argument #2 ($args) must be a list array",
        ),
        (
            "<?php pcntl_exec('/bin/true', [\"a\\0\"]);",
            "pcntl_exec(): Argument #2 ($args) individual argument must not contain null bytes",
        ),
    ] {
        let error = error_at(PhpVersion::Php86, source).expect("PHP 8.6 must reject");
        assert!(error.contains(message), "{error}");
        assert!(
            error_at(PhpVersion::Php85, source).is_none(),
            "PHP 8.5 must accept: {source}"
        );
    }
}

/// PHP 8.6 reports hash_file()'s filename as argument #2 for a NUL byte.
#[test]
fn test_php86_hash_file_nul_filename_argument_number() {
    use elephc::php_version::PhpVersion;

    let source = "<?php hash_file('md5', \"a\\0\");";
    let error = error_at(PhpVersion::Php86, source).expect("PHP 8.6 must reject the NUL filename");
    assert!(
        error.contains("hash_file(): Argument #2 ($filename) must not contain any null bytes"),
        "{error}"
    );
    assert!(
        error_at(PhpVersion::Php85, source).is_none(),
        "PHP 8.5 must accept the call"
    );
}
