//! Purpose:
//! End-to-end tests for the file and line PHP gives diagnostics of interpreted code:
//! `<file>(<line of eval>) : eval()'d code`, and the line inside the evaluated text.
//!
//! Called from:
//! - `cargo test --test codegen_tests_eval` through Rust's test harness.
//!
//! Key details:
//! - Every fragment depends on `$argc`, so the interpreter runs it instead of the compiler.
//! - Each program records its diagnostics through an error handler, with the main script's path
//!   replaced by `MAIN`; the expected places follow PHP 8.5.

use crate::support::*;

/// A handler that prints `message @ file:line`.
const REPORT: &str = r#"<?php
function report(int $level, string $message, string $file, int $line): bool {
    echo $message, " @ ", str_replace(__FILE__, "MAIN", $file), ":", $line, "\n";
    return true;
}
set_error_handler('report');
"#;

/// Runs a program behind `REPORT`, whose own lines are 1 to 6, and returns its output.
fn reported(source: &str) -> String {
    let output = compile_and_run_capture(&format!("{REPORT}{source}"));
    assert!(output.success, "{}{}", output.stdout, output.stderr);
    output.stdout
}

/// Each statement reports its own line, a multi-line expression the line of the operand that was
/// evaluated last, and a loop condition its own line on every turn.
#[test]
fn test_eval_diagnostics_name_the_evaluated_line() {
    let out = reported(r#"$one = $argc > 0 ? 'echo $a;' : '';
$many = $argc > 0 ? '
echo $b;
$list = [
    1,
    $c,
    strlen(
        $d .
        "x"
    ),
];
$i = 0;
while ($i < 2 &&
    $e === null) {
    $i++;
}
if ($i === 2) {
    trigger_error("in a block");
}
' : '';
eval($one);
eval($many);
trigger_error("main");
"#);
    assert_eq!(out, "\
Undefined variable $a @ MAIN(27) : eval()'d code:1
Undefined variable $b @ MAIN(28) : eval()'d code:2
Undefined variable $c @ MAIN(28) : eval()'d code:5
Undefined variable $d @ MAIN(28) : eval()'d code:8
Undefined variable $e @ MAIN(28) : eval()'d code:13
Undefined variable $e @ MAIN(28) : eval()'d code:13
in a block @ MAIN(28) : eval()'d code:17
main @ MAIN:29
");
}

/// A body keeps the file and lines of the text that declared it, whoever calls it, and the
/// caller's place comes back after the call. A nested `eval()` names both levels.
#[test]
fn test_eval_diagnostics_follow_declarations_and_nesting() {
    let out = reported(r#"function compiled(): void { trigger_error("compiled"); }
$code = $argc > 0 ? '
function late() {
    trigger_error("late");
}
class Chain {
    public function step() {
        trigger_error("step");
        return $this;
    }
    public static function boot() { trigger_error("boot"); }
}
$closure = function () {
    trigger_error("closure");
};
(new Chain)
    ->step()
    ->step();
compiled(); trigger_error("after");
eval("
trigger_error(\"nested\");");
trigger_error("back");
' : '';
eval($code);
late();
eval($argc > 0 ? '$closure();' : '');
Chain::boot();
call_user_func('late');
eval($argc > 0 ? 'late(); trigger_error("other");' : '');
"#);
    assert_eq!(out, "\
step @ MAIN(30) : eval()'d code:7
step @ MAIN(30) : eval()'d code:7
compiled @ MAIN:7
after @ MAIN(30) : eval()'d code:18
nested @ MAIN(30) : eval()'d code(19) : eval()'d code:2
back @ MAIN(30) : eval()'d code:21
late @ MAIN(30) : eval()'d code:3
closure @ MAIN(30) : eval()'d code:13
boot @ MAIN(30) : eval()'d code:10
late @ MAIN(30) : eval()'d code:3
late @ MAIN(30) : eval()'d code:3
other @ MAIN(35) : eval()'d code:1
");
}

/// The displayed text, `error_get_last()` and `debug_backtrace()` agree on the place.
#[test]
fn test_eval_place_is_shared_by_every_reader() {
    let output = compile_and_run_capture_merged(r#"<?php
$code = $argc > 0 ? '
echo $missing;
$last = error_get_last();
function where() { return debug_backtrace()[0]; }
$frame =
    where();
' : '';
eval($code);
echo str_replace(__FILE__, "MAIN", $last["file"]), ":", $last["line"], "\n";
echo str_replace(__FILE__, "MAIN", $frame["file"]), ":", $frame["line"], "\n";
"#);
    assert!(output.success, "{}{}", output.stdout, output.stderr);
    let (warning, readers) = output.stdout.split_once(" on line 2\n").expect(&output.stdout);
    assert!(warning.trim_start().starts_with("Warning: Undefined variable $missing in "), "{warning}");
    assert!(warning.ends_with(".php(9) : eval()'d code"), "{warning}");
    assert_eq!(readers, "MAIN(9) : eval()'d code:2\nMAIN(9) : eval()'d code:6\n");
}

/// A fragment the compiler can read is compiled instead of interpreted, and names the same place.
/// The same text evaluated on two lines reports each of them.
#[test]
fn test_literal_eval_diagnostics_name_the_evaluated_line() {
    let out = reported(r#"$name = "x";
eval('trigger_error("one");');
eval('trigger_error("one");');
eval('

trigger_error($name);');
trigger_error("main");
"#);
    assert_eq!(out, "\
one @ MAIN(8) : eval()'d code:1
one @ MAIN(9) : eval()'d code:1
x @ MAIN(10) : eval()'d code:3
main @ MAIN:13
");
    let output = compile_and_run_capture_merged("<?php\n\neval('echo 1;');\necho headers_sent($file, $line), str_replace(__FILE__, 'MAIN', $file), ':', $line;\n");
    assert_eq!(output.stdout, "11MAIN(3) : eval()'d code:1", "{}", output.stderr);
}
