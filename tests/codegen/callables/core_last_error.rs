//! Purpose:
//! End-to-end tests for `error_get_last()` and `error_clear_last()`.
//!
//! Called from:
//! - `cargo test --test codegen_tests_core test_core_last_error_`.
//!
//! Key details:
//! - Expected output was taken from PHP 8.6.0 (`php -n`). The fixtures compare the recorded
//!   file with `__FILE__` because the test harness picks the source path.
//! - php-src records an error whenever its default path runs: also under `@` and with the
//!   level masked out of `error_reporting`, but not when a handler returns anything other
//!   than `false`.

use crate::support::*;

/// The PHP helper every fixture uses to print a recorded error on one line.
const SHOW: &str = r#"<?php
function show($e) {
    if ($e === null) { echo "null\n"; return; }
    echo implode("|", array_keys($e)), "\n";
    echo $e["type"], " ", $e["message"], " ", $e["file"] === __FILE__ ? "same-file" : $e["file"], " ", $e["line"], "\n";
}
"#;

/// Verifies the recorded runtime warnings and user errors, the reset, the reporting mask,
/// handler results and the dynamic call forms, against PHP 8.6.
#[test]
fn test_core_last_error_records_the_default_error_path() {
    let out = compile_and_run(&format!(
        "{SHOW}{}",
        r#"show(error_get_last());
$a = [];
$x = @$a[5];
show(error_get_last());
error_clear_last();
show(error_get_last());
@trigger_error("user notice", E_USER_NOTICE);
show(error_get_last());
error_reporting(0);
trigger_error("hidden", E_USER_WARNING);
error_reporting(E_ALL);
show(error_get_last());
set_error_handler(function ($no, $str) { return true; });
trigger_error("handled", E_USER_WARNING);
show(error_get_last());
set_error_handler(function ($no, $str) { return false; });
@trigger_error("declined", E_USER_DEPRECATED);
show(error_get_last());
restore_error_handler();
restore_error_handler();
$f = "error_clear_last";
$f();
show(call_user_func("error_get_last"));
$y = @$a["k"];
$g = "error_get_last";
show($g());
"#
    ));
    assert_eq!(
        out,
        "null\n\
         type|message|file|line\n\
         2 Undefined array key 5 same-file 9\n\
         null\n\
         type|message|file|line\n\
         1024 user notice same-file 13\n\
         type|message|file|line\n\
         512 hidden same-file 16\n\
         type|message|file|line\n\
         512 hidden same-file 16\n\
         type|message|file|line\n\
         16384 declined same-file 23\n\
         null\n\
         type|message|file|line\n\
         2 Undefined array key \"k\" same-file 30\n"
    );
}

/// Verifies `dl()` answers as PHP 8.6 does with `enable_dl` off, for direct, suppressed and
/// dynamic calls, and that its warning is the recorded last error.
#[test]
fn test_core_last_error_dl_warns_and_returns_false() {
    let output = compile_and_run_capture_raw(
        r#"<?php
var_dump(dl("missing_extension"));
var_dump(@dl("other"));
$e = error_get_last();
echo $e["type"], " ", $e["message"], "\n";
$f = "dl";
var_dump(@$f("dynamic"));
"#,
    );
    assert!(output.success, "{}", output.stderr);
    let warning = "\nWarning: dl(): Dynamically loaded extensions aren't enabled in ";
    assert!(output.stdout.starts_with(warning), "{}", output.stdout);
    let tail = output.stdout.split_once(" on line 2\n").map(|(_, tail)| tail);
    assert_eq!(
        tail,
        Some("bool(false)\nbool(false)\n2 dl(): Dynamically loaded extensions aren't enabled\nbool(false)\n"),
        "{}",
        output.stdout
    );
}

/// Verifies that diagnostics raised inside `eval()` are recorded too, including a masked
/// `trigger_error` whose default output the interpreter writes itself, and that eval code
/// clears the same record, against PHP 8.6.
///
/// The fixture prints no location: eval diagnostics still name the `eval()` call site where
/// PHP names `file(N) : eval()'d code` and the fragment line (journal task 5f3adba5), and the
/// record carries the site elephc displays.
#[test]
fn test_core_last_error_records_eval_diagnostics() {
    let out = compile_and_run(
        r#"<?php
error_reporting(0);
eval('trigger_error("from eval", E_USER_WARNING);');
error_reporting(E_ALL);
$e = error_get_last();
echo $e["type"], " ", $e["message"], "\n";
eval('$a = []; $b = @$a["x"];');
$e = error_get_last();
echo $e["type"], " ", $e["message"], "\n";
eval('error_clear_last();');
var_dump(error_get_last());
"#,
    );
    assert_eq!(out, "512 from eval\n2 Undefined array key \"x\"\nNULL\n");
}
