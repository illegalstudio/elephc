//! Purpose:
//! End-to-end coverage for runtime fatals honouring `display_errors` like php: the uncaught
//! exception report and the memory-exhausted report go to stdout for `1`, to stderr for `stderr`,
//! and nowhere for `0`, with exit status 255 in every case.
//!
//! Called from:
//! - `tests/codegen/runtime_gc.rs` in the codegen integration test suite.
//!
//! Key details:
//! - The fixtures read the RAW stdout and stderr separately (the harness split would hide which
//!   stream held the text). The mode is set both at compile time (`--ini display_errors=...`) and at
//!   run time (`ini_set('display_errors', ...)` before the fatal).
//! - Reference: `php -n -d display_errors=<0|1|stderr> file.php` on php 8.5; `log_errors` is off
//!   with `-n`, and elephc does not implement `log_errors`/`error_log` for warnings either.

use crate::support::*;

/// What the report must look like for a fatal kind, regardless of the stream it lands on.
struct Fatal {
    /// Source of the fixture, with a `{INI}` placeholder replaced by an optional `ini_set` call.
    source: &'static str,
    /// Extra `--ini` options for the memory limit, if the fatal needs one.
    ini: &'static [&'static str],
    /// Text the report must contain when it is displayed.
    needle: &'static str,
}

/// An uncaught exception whose trace needs the frame readers.
const UNCAUGHT: Fatal = Fatal {
    source: "<?php\n{INI}echo \"before\\n\";\nthrow new RuntimeException(\"boom\");\n",
    ini: &[],
    needle: "Fatal error: Uncaught RuntimeException: boom in ",
};

/// A memory exhaustion at a known statement.
const MEMORY: Fatal = Fatal {
    source: "<?php\n{INI}echo \"before\\n\";\n$s = str_repeat(\"x\", 3 * 1024 * 1024);\n",
    ini: &["memory_limit=2M"],
    needle: "Fatal error: Allowed memory size of 2097152 bytes exhausted",
};

/// An error thrown by the compiler-synthesised path that exists when no frame reader is live.
const SYNTHESISED: Fatal = Fatal {
    source: "<?php\n{INI}echo \"before\\n\";\necho intdiv($argc, 0);\n",
    ini: &[],
    needle: "Fatal error: Uncaught DivisionByZeroError: Division by zero",
};

/// Compiles `fatal` with the compile-time `display_errors` value (when given) and a run-time
/// `ini_set` value (when given), runs it, and returns its raw stdout, stderr and exit code.
fn run_fatal(
    prefix: &str,
    fatal: &Fatal,
    compile_time: Option<&str>,
    run_time: Option<&str>,
) -> (String, String, Option<i32>) {
    let dir = make_cli_test_dir(prefix);
    let php_path = dir.join("main.php");
    let ini_call = run_time
        .map(|value| format!("ini_set('display_errors', '{value}');\n"))
        .unwrap_or_default();
    fs::write(&php_path, fatal.source.replace("{INI}", &ini_call)).unwrap();
    let mut command = elephc_cli_command(&dir);
    for option in fatal.ini {
        command.args(["--ini", option]);
    }
    if let Some(value) = compile_time {
        command.args(["--ini", &format!("display_errors={value}")]);
    }
    let compile = command.arg(&php_path).output().unwrap();
    assert!(compile.status.success(), "{}", String::from_utf8_lossy(&compile.stderr));
    let run = run_binary(&dir.join("main"), &dir);
    fs::remove_dir_all(&dir).unwrap();
    (
        String::from_utf8_lossy(&run.stdout).into_owned(),
        String::from_utf8_lossy(&run.stderr).into_owned(),
        run.status.code(),
    )
}

/// Asserts the three display_errors outcomes for one fatal kind and one way of setting the mode.
fn assert_routing(name: &str, fatal: &Fatal, via_ini_set: bool) {
    for (mode, on_stdout, on_stderr) in [("1", true, false), ("stderr", false, true), ("0", false, false)] {
        let (compile_time, run_time) =
            if via_ini_set { (None, Some(mode)) } else { (Some(mode), None) };
        let (stdout, stderr, code) = run_fatal(
            &format!("elephc_fatal_route_{name}_{mode}"),
            fatal,
            compile_time,
            run_time,
        );
        let label = format!("{name} display_errors={mode} via_ini_set={via_ini_set}");
        assert_eq!(code, Some(255), "{label}: stdout={stdout:?} stderr={stderr:?}");
        assert!(stdout.starts_with("before\n"), "{label}: ordinary output must survive: {stdout:?}");
        assert_eq!(stdout.contains(fatal.needle), on_stdout, "{label}: stdout={stdout:?}");
        assert_eq!(stderr.contains(fatal.needle), on_stderr, "{label}: stderr={stderr:?}");
        if !on_stdout {
            assert_eq!(stdout, "before\n", "{label}: nothing but the echo may reach stdout");
        }
        if !on_stderr {
            assert_eq!(stderr, "", "{label}: nothing may reach stderr");
        }
    }
}

/// An uncaught exception follows the compiled `display_errors` value.
#[test]
fn test_uncaught_exception_fatal_honours_compiled_display_errors() {
    assert_routing("uncaught_ct", &UNCAUGHT, false);
}

/// An uncaught exception follows a run-time `ini_set('display_errors', ...)`.
#[test]
fn test_uncaught_exception_fatal_honours_runtime_display_errors() {
    assert_routing("uncaught_rt", &UNCAUGHT, true);
}

/// A memory exhaustion follows the compiled `display_errors` value.
#[test]
fn test_memory_exhausted_fatal_honours_compiled_display_errors() {
    assert_routing("memory_ct", &MEMORY, false);
}

/// A memory exhaustion follows a run-time `ini_set('display_errors', ...)`.
#[test]
fn test_memory_exhausted_fatal_honours_runtime_display_errors() {
    assert_routing("memory_rt", &MEMORY, true);
}

/// The short uncaught path emitted when no frame reader is live follows the compiled value.
#[test]
fn test_synthesised_uncaught_fatal_honours_compiled_display_errors() {
    assert_routing("synth_ct", &SYNTHESISED, false);
}

/// The short uncaught path follows a run-time `ini_set`.
#[test]
fn test_synthesised_uncaught_fatal_honours_runtime_display_errors() {
    assert_routing("synth_rt", &SYNTHESISED, true);
}

/// Output buffers are still flushed before an uncaught report that is routed away from stdout, so
/// the program's own text is not lost when display_errors=stderr.
#[test]
fn test_uncaught_fatal_routed_to_stderr_still_flushes_output_buffers() {
    let fatal = Fatal {
        source: "<?php\n{INI}ob_start();\necho \"buffered\\n\";\nthrow new RuntimeException(\"boom\");\n",
        ini: &[],
        needle: "Fatal error: Uncaught RuntimeException: boom in ",
    };
    let (stdout, stderr, code) = run_fatal("elephc_fatal_route_ob", &fatal, Some("stderr"), None);
    assert_eq!(code, Some(255), "{stdout:?} {stderr:?}");
    assert_eq!(stdout, "buffered\n");
    assert!(stderr.contains(fatal.needle), "{stderr:?}");
}

/// A shutdown function runs after the report, and what it prints is ordinary output: it reaches
/// stdout when the report itself is discarded (display_errors=0) or sent to stderr.
#[test]
fn test_shutdown_function_output_is_not_routed_with_the_report() {
    let fatal = Fatal {
        source: "<?php\n{INI}register_shutdown_function(function () { echo \"shutdown\\n\"; });\necho \"before\\n\";\nthrow new RuntimeException(\"boom\");\n",
        ini: &[],
        needle: "Fatal error: Uncaught RuntimeException: boom in ",
    };
    for (mode, on_stderr) in [("0", false), ("stderr", true)] {
        let (stdout, stderr, code) =
            run_fatal(&format!("elephc_fatal_route_shutdown_{mode}"), &fatal, Some(mode), None);
        assert_eq!(code, Some(255), "display_errors={mode}: {stdout:?} {stderr:?}");
        assert_eq!(stdout, "before\nshutdown\n", "display_errors={mode}");
        assert_eq!(stderr.contains(fatal.needle), on_stderr, "display_errors={mode}: {stderr:?}");
        assert!(!stderr.contains("shutdown\n"), "display_errors={mode}: {stderr:?}");
    }
}

/// `ob_start()` called from inside an output handler. php: a plain fatal, with the message
/// `ob_start(): Cannot use output buffering in output buffering display handlers`.
const OB_IN_HANDLER: Fatal = Fatal {
    source: "<?php\n{INI}echo \"before\\n\";\nob_start(function ($b) { ob_start(); return $b; });\necho \"x\";\nob_end_flush();\n",
    ini: &[],
    needle: "Fatal error: ob_start(): Cannot use output buffering in output buffering display handlers in ",
};

/// A `sprintf()` format that consumes more arguments than were passed.
const SPRINTF_ARGCOUNT: Fatal = Fatal {
    source: "<?php\n{INI}echo \"before\\n\";\n$f = \"%s%s\";\necho sprintf($f, \"a\");\n",
    ini: &[],
    needle: "Fatal error: Uncaught ArgumentCountError: sprintf(): too few arguments",
};

/// A `sprintf()` format with a specifier php does not define.
const SPRINTF_SPECIFIER: Fatal = Fatal {
    source: "<?php\n{INI}echo \"before\\n\";\n$f = \"%n\";\necho sprintf($f, 5);\n",
    ini: &[],
    needle: "Fatal error: Uncaught ValueError: Unknown format specifier",
};

/// Unbounded recursion that hits the call-stack guard.
const STACK_OVERFLOW: Fatal = Fatal {
    source: "<?php\n{INI}echo \"before\\n\";\nfunction deep(int $n): int { return 1 + deep($n + 1); }\necho deep(0);\n",
    ini: &[],
    needle: "Fatal error: Maximum call stack size reached. Infinite recursion?",
};

/// `ob_start()` inside an output handler follows the compiled `display_errors` value.
#[test]
fn test_ob_start_in_handler_fatal_honours_compiled_display_errors() {
    assert_routing("obhandler_ct", &OB_IN_HANDLER, false);
}

/// `ob_start()` inside an output handler follows a run-time `ini_set`.
#[test]
fn test_ob_start_in_handler_fatal_honours_runtime_display_errors() {
    assert_routing("obhandler_rt", &OB_IN_HANDLER, true);
}

/// The `sprintf()` argument-count fatal follows the compiled `display_errors` value.
#[test]
fn test_sprintf_argument_count_fatal_honours_compiled_display_errors() {
    assert_routing("sprintf_args_ct", &SPRINTF_ARGCOUNT, false);
}

/// The `sprintf()` argument-count fatal follows a run-time `ini_set`.
#[test]
fn test_sprintf_argument_count_fatal_honours_runtime_display_errors() {
    assert_routing("sprintf_args_rt", &SPRINTF_ARGCOUNT, true);
}

/// The `sprintf()` unknown-specifier fatal follows the compiled `display_errors` value.
#[test]
fn test_sprintf_specifier_fatal_honours_compiled_display_errors() {
    assert_routing("sprintf_spec_ct", &SPRINTF_SPECIFIER, false);
}

/// The `sprintf()` unknown-specifier fatal follows a run-time `ini_set`.
#[test]
fn test_sprintf_specifier_fatal_honours_runtime_display_errors() {
    assert_routing("sprintf_spec_rt", &SPRINTF_SPECIFIER, true);
}

/// The call-stack guard fatal follows the compiled `display_errors` value.
#[test]
fn test_stack_overflow_fatal_honours_compiled_display_errors() {
    assert_routing("stack_ct", &STACK_OVERFLOW, false);
}

/// The call-stack guard fatal follows a run-time `ini_set`.
#[test]
fn test_stack_overflow_fatal_honours_runtime_display_errors() {
    assert_routing("stack_rt", &STACK_OVERFLOW, true);
}

/// The default (`display_errors=1`) puts these fatals on stdout with php's leading blank line,
/// not on stderr as they used to be.
#[test]
fn test_runtime_fatals_default_to_stdout_with_a_leading_blank_line() {
    for (name, fatal) in [("ob", &OB_IN_HANDLER), ("args", &SPRINTF_ARGCOUNT), ("stack", &STACK_OVERFLOW)] {
        let (stdout, stderr, code) = run_fatal(&format!("elephc_fatal_default_{name}"), fatal, None, None);
        assert_eq!(code, Some(255), "{name}: {stdout:?} {stderr:?}");
        assert!(stdout.starts_with("before\n\nFatal error: "), "{name}: {stdout:?}");
        assert_eq!(stderr, "", "{name}");
    }
}

/// php treats the `ob_start()` and `sprintf()` failures as real fatals: the shutdown functions
/// run after the report and `error_get_last()` returns `E_ERROR` with the message, the site's
/// line and the script, in every display mode.
#[test]
fn test_runtime_fatals_run_shutdown_functions_and_record_the_error() {
    let shutdown = "register_shutdown_function(function () { $e = error_get_last(); \
        echo \"SHUT \", $e['type'], \" line=\", $e['line'], \" \", basename($e['file']), \" \", $e['message'], \"\\n\"; });\n";
    for (name, tail, message) in [
        (
            "ob",
            "ob_start(function ($b) { ob_start(); return $b; });\necho \"x\";\nob_end_flush();\n",
            "ob_start(): Cannot use output buffering in output buffering display handlers",
        ),
        (
            "args",
            "$f = \"%s%s\";\necho sprintf($f, \"a\");\n",
            "Uncaught ArgumentCountError: sprintf(): too few arguments",
        ),
        (
            "spec",
            "$f = \"%n\";\necho sprintf($f, 5);\n",
            "Uncaught ValueError: Unknown format specifier",
        ),
    ] {
        let fatal = Fatal {
            source: Box::leak(format!("<?php\n{shutdown}echo \"before\\n\";\n{tail}").into_boxed_str()),
            ini: &[],
            needle: "Fatal error: ",
        };
        for mode in ["1", "0", "stderr"] {
            let (stdout, stderr, code) =
                run_fatal(&format!("elephc_fatal_shutdown_{name}_{mode}"), &fatal, Some(mode), None);
            let label = format!("{name} display_errors={mode}: {stdout:?} {stderr:?}");
            assert_eq!(code, Some(255), "{label}");
            let expected = format!("SHUT 1 line=");
            assert!(stdout.contains(&expected), "{label}");
            assert!(stdout.contains(&format!(" main.php {message}\n")), "{label}");
            assert!(stdout.ends_with("\n") && stdout.lines().last().unwrap().starts_with("SHUT 1 "), "{label}");
            assert_eq!(stdout.contains("Fatal error: "), mode == "1", "{label}");
            assert_eq!(stderr.contains("Fatal error: "), mode == "stderr", "{label}");
        }
    }
}
