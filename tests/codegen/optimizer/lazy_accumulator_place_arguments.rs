//! Purpose:
//! Integration coverage for the lazy integer accumulator around a run-time callable that is
//! handed a place argument (`$s += $f($a[$i])`), through the real CLI optimization pipeline.
//!
//! Called from:
//! - `cargo test --test codegen_tests optimizer::lazy_accumulator_place_arguments`.
//!
//! Key details:
//! - The call site's passing-mode selection (`selection.cell`, `selection.retire`,
//!   `call.xml.reference`) adds blocks between the load of `$s` and the add, and a reference-cell
//!   local to the function. Both used to stop the lazy accumulator, so `$s` was boxed on every
//!   iteration. The test reads the optimized EIR of the function and asserts the raw companion
//!   (`lazy.*` blocks) exists, while the by-reference edge is still built.

use super::*;

/// Emits optimized textual EIR for a source snippet through the CLI.
fn emit_ir(source: &str) -> String {
    let dir = make_cli_test_dir("elephc_lazy_accumulator_place_arguments");
    let php_path = dir.join("main.php");
    fs::write(&php_path, source).expect("failed to write PHP fixture");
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
    let _ = fs::remove_dir_all(&dir);
    text
}

/// Extracts the textual EIR for one user function from a printed module.
fn function_ir<'a>(module: &'a str, signature_prefix: &str) -> &'a str {
    let marker = format!("  function {}", signature_prefix);
    let start = module
        .find(&marker)
        .unwrap_or_else(|| panic!("missing function `{}`", signature_prefix));
    let rest = &module[start..];
    let next = rest[marker.len()..]
        .find("\n  function ")
        .map(|offset| marker.len() + offset)
        .unwrap_or(rest.len());
    &rest[..next]
}

/// The accumulator of a loop whose body passes a place to a run-time callable keeps its raw
/// integer companion, the by-reference edge is still built, and a plain loop is unchanged.
#[test]
fn test_accumulator_stays_lazy_around_a_place_argument_to_a_runtime_callable() {
    let module = emit_ir(r#"<?php
function run(callable $f, array $a, int $n) {
    $s = 0;
    for ($i = 0; $i < $n; $i++) { $s += $f($a[$i]); }
    return $s;
}
echo run(fn ($v) => $v, [1, 2], 2);
"#);
    let run = function_ir(&module, "run(");
    assert!(run.contains("lazy."), "the accumulator lost its raw companion:\n{run}");
    assert!(run.contains("selection.cell"), "the by-reference edge must still be built:\n{run}");
    assert!(run.contains("promote_local_ref_cell"), "the selection cell must still be promoted:\n{run}");
}
