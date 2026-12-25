//! Purpose:
//! Runs one interpreted fragment behind a fixed compiled program and returns what it printed.
//!
//! Called from:
//! - The `eval_*` test modules that compare a whole fragment with PHP's output.
//!
//! Key details:
//! - The fragment depends on `$argc`, so the interpreter runs it instead of the compiler.
//! - Diagnostics go through an error handler that prints `message @ file:line`, with the main
//!   script's path replaced by `MAIN`; PHP runs the same program unchanged.

use crate::support::*;

/// The compiled program in front of a fragment: helpers, the error handler and a shared stream.
const PROGRAM: &str = r##"<?php
const MAIN = __FILE__;
function report(int $level, string $message, string $file, int $line): bool {
    echo $message, " @ ", str_replace(MAIN, "MAIN", $file), ":", $line, "\n";
    return true;
}
function compiled_thrower(): void { throw new Exception("compiled"); }
function compiled_int(int $value): int { return $value; }
set_error_handler('report');
$shared = fopen("php://temp", "w+");
$fragment = $argc > 0 ? <<<'FRAGMENT'
"##;

/// Returns the whole program that evaluates `fragment`.
pub(super) fn program(fragment: &str) -> String {
    format!("{PROGRAM}{fragment}FRAGMENT : '';\neval($fragment);\n")
}

/// Runs a fragment and returns its output.
pub(super) fn evaluated(fragment: &str) -> String {
    let output = compile_and_run_capture(&program(fragment));
    assert!(output.success, "{}{}", output.stdout, output.stderr);
    output.stdout
}

/// Runs a fragment that reads `input` from the process's standard input.
pub(super) fn evaluated_with_input(fragment: &str, input: &str) -> String {
    compile_and_run_with_stdin(&program(fragment), input)
}
