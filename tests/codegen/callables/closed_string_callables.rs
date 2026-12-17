//! Purpose:
//! Size regression coverage for string callables whose names the program writes down: a variable
//! bound only to function-name literals, handed to `is_callable()` / `call_user_func()`, must
//! keep exactly those functions instead of opening the whole callable surface.
//!
//! Called from:
//! - `cargo test --test codegen_tests_core callables::closed_string_callables`.
//!
//! Key details:
//! - Counter style, like the invoker counters: the test reads the optimized EIR and counts the
//!   functions of the module. The open surface (any function reachable by name) links several
//!   hundred functions (session, filter, DateTime, Uri, ...); the closed one links a few dozen.
//! - The open cases keep the full surface, because php lets an unknown string name any function.

use crate::support::*;

/// Emits optimized textual EIR for a source snippet through the CLI.
fn emit_ir(source: &str) -> String {
    let dir = make_cli_test_dir("elephc_closed_string_callables");
    let php_path = dir.join("main.php");
    std::fs::write(&php_path, source).expect("failed to write PHP fixture");
    let output = elephc_cli_command(&dir)
        .arg("--emit-ir")
        .arg(&php_path)
        .output()
        .expect("failed to run elephc --emit-ir");
    assert!(
        output.status.success(),
        "elephc --emit-ir failed: stderr={}",
        String::from_utf8_lossy(&output.stderr)
    );
    let text = String::from_utf8(output.stdout).expect("EIR output should be UTF-8");
    let _ = std::fs::remove_dir_all(&dir);
    text
}

/// Number of functions the module defines.
fn function_count(module: &str) -> usize {
    module.lines().filter(|line| line.starts_with("  function ")).count()
}

/// A variable bound to a choice between function-name literals reaches only those functions,
/// through `call_user_func()` (`is_callable()` is a probe: it keeps the whole prelude so a missing function never answers wrongly).
#[test]
fn test_literal_bound_callback_variable_keeps_only_its_functions() {
    let module = emit_ir(
        r#"<?php
$n = $argc > 5 ? 'strrev' : 'strtoupper';
echo call_user_func($n, 'abc'), "\n";
"#,
    );
    let count = function_count(&module);
    assert!(count < 80, "closed string callable linked {count} functions");
    assert!(!module.contains("  function session_start("), "session library linked");
    assert!(!module.contains("  function DateTime::"), "DateTime linked");
}

/// A parameter (or any computed string) can name any function, so the surface stays open.
#[test]
fn test_unresolved_string_callback_keeps_the_open_surface() {
    let module = emit_ir(
        r#"<?php
function run(string $f) { return call_user_func($f, 'abc'); }
echo run($argc > 5 ? 'strrev' : 'strtoupper'), "\n";
"#,
    );
    assert!(function_count(&module) > 200, "open surface was narrowed");
    assert!(module.contains("  function session_start("), "open surface lost a callable function");
}

/// A later computed rebinding of the variable reopens the surface even when the first binding
/// is a literal: the call can see either value.
#[test]
fn test_literal_bound_variable_with_a_computed_rebinding_stays_open() {
    let module = emit_ir(
        r#"<?php
$n = 'strtoupper';
if ($argc > 5) { $n = $argv[1]; }
echo call_user_func($n, 'abc'), "\n";
"#,
    );
    assert!(function_count(&module) > 200, "computed rebinding narrowed the surface");
}

/// The closed program still computes what php computes.
#[test]
fn test_literal_bound_callback_variable_runs_like_php() {
    let out = compile_and_run(
        r#"<?php
$n = $argc > 5 ? 'strrev' : 'strtoupper';
var_dump(is_callable($n));
echo call_user_func($n, 'abc'), "\n";
$m = 'no_such_function_here';
var_dump(is_callable($m));
"#,
    );
    assert_eq!(out, "bool(true)\nABC\nbool(false)\n");
}
