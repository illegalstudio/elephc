//! Purpose:
//! End-to-end codegen tests for the scope builtins `extract()` and `compact()`.
//!
//! Called from:
//! - `cargo test --test codegen_tests_data extract` / `compact` through Rust's test harness.
//!
//! Key details:
//! - Fixtures compile inline PHP to native binaries and compare stdout (and stderr for the
//!   warning paths) against php-src ext/standard/array.c semantics.
//! - `extract()` imports through the materialized dynamic symbol table (the eval scope), so
//!   every fixture exercises the scope-write barrier: locals are flushed before the call and
//!   reloaded after it.
//! - EXTR_REFS currently imports by value (the imported name does not alias the array element);
//!   true reference semantics need the dynamic reference-cell slot machinery and are tracked as
//!   a follow-up bead. The EXTR_REFS fixture asserts the import itself and pins the current
//!   by-value behavior so the deviation is visible.

use crate::support::*;

/// Verifies the default EXTR_OVERWRITE mode imports every valid string key and returns the count.
#[test]
fn test_extract_default_overwrite_imports_and_counts() {
    let source = r#"<?php
$a = ["x" => 1, "y" => "two"];
$count = extract($a);
echo $count, "|", $x, "|", $y;
"#;
    assert_eq!(compile_and_run(source), "2|1|two");
}

/// Verifies EXTR_OVERWRITE replaces an existing local with the imported value.
#[test]
fn test_extract_overwrite_replaces_existing_local() {
    let source = r#"<?php
$x = 99;
extract(["x" => 1]);
echo $x;
"#;
    assert_eq!(compile_and_run(source), "1");
}

/// Verifies EXTR_SKIP keeps an existing local and still imports missing names.
#[test]
fn test_extract_skip_keeps_existing_locals() {
    let source = r#"<?php
$x = 99;
$count = extract(["x" => 1, "y" => 2], EXTR_SKIP);
echo $count, "|", $x, "|", $y;
"#;
    assert_eq!(compile_and_run(source), "1|99|2");
}

/// Verifies EXTR_PREFIX_ALL imports every key under prefix + "_" + key, including numeric keys.
#[test]
fn test_extract_prefix_all_prefixes_every_key() {
    let source = r#"<?php
$count = extract(["x" => 1, 5 => "five"], EXTR_PREFIX_ALL, "pre");
echo $count, "|", $pre_x, "|", $pre_5;
"#;
    assert_eq!(compile_and_run(source), "2|1|five");
}

/// Verifies numeric keys import nothing without a prefixing mode (php-src skips them).
#[test]
fn test_extract_numeric_keys_are_skipped_by_default() {
    let source = r#"<?php
$count = extract([0 => "a", 5 => "b"]);
echo $count;
"#;
    assert_eq!(compile_and_run(source), "0");
}

/// Verifies EXTR_PREFIX_SAME prefixes only the keys that collide with an existing local.
#[test]
fn test_extract_prefix_same_prefixes_only_collisions() {
    let source = r#"<?php
$x = 99;
$count = extract(["x" => 1, "y" => 2], EXTR_PREFIX_SAME, "p");
echo $count, "|", $x, "|", $p_x, "|", $y;
"#;
    assert_eq!(compile_and_run(source), "2|99|1|2");
}

/// Verifies EXTR_IF_EXISTS imports only names that already exist in the scope.
#[test]
fn test_extract_if_exists_imports_only_existing_names() {
    let source = r#"<?php
$x = 99;
$count = extract(["x" => 1, "y" => 2], EXTR_IF_EXISTS);
echo $count, "|", $x;
"#;
    assert_eq!(compile_and_run(source), "1|1");
}

/// Verifies EXTR_PREFIX_IF_EXISTS prefixes existing names and skips missing ones.
#[test]
fn test_extract_prefix_if_exists_prefixes_existing_names() {
    let source = r#"<?php
$x = 99;
$count = extract(["x" => 1, "y" => 2], EXTR_PREFIX_IF_EXISTS, "p");
echo $count, "|", $x, "|", $p_x;
"#;
    assert_eq!(compile_and_run(source), "1|99|1");
}

/// Verifies EXTR_PREFIX_INVALID prefixes only keys that are not valid variable names.
#[test]
fn test_extract_prefix_invalid_prefixes_invalid_keys_only() {
    let source = r#"<?php
$count = extract(["1bad" => "a", "ok" => "b"], EXTR_PREFIX_INVALID, "p");
echo $count, "|", $p_1bad, "|", $ok;
"#;
    assert_eq!(compile_and_run(source), "2|a|b");
}

/// Verifies keys that are not valid variable names are skipped by the plain modes.
#[test]
fn test_extract_invalid_variable_names_are_skipped() {
    let source = r#"<?php
$count = extract(["1bad" => "a", "ok" => "b", "" => "c"]);
echo $count, "|", $ok;
"#;
    assert_eq!(compile_and_run(source), "1|b");
}

/// Verifies an empty array imports nothing and returns zero.
#[test]
fn test_extract_empty_array_returns_zero() {
    let source = r#"<?php
echo extract([]);
"#;
    assert_eq!(compile_and_run(source), "0");
}

/// Verifies a packed (list) array imports nothing under the default mode, like php-src's
/// HT_IS_PACKED early return.
#[test]
fn test_extract_packed_array_imports_nothing_by_default() {
    let source = r#"<?php
$count = extract(["a", "b"]);
echo $count;
"#;
    assert_eq!(compile_and_run(source), "0");
}

/// Verifies the function name is case-insensitive like every PHP builtin.
#[test]
fn test_extract_call_is_case_insensitive() {
    let source = r#"<?php
EXTRACT(["x" => 7]);
echo $x;
"#;
    assert_eq!(compile_and_run(source), "7");
}

/// Verifies an unqualified call inside a namespace falls back to the global builtin.
#[test]
fn test_extract_namespaced_call_falls_back_to_global() {
    let source = r#"<?php
namespace App;
extract(["x" => 3]);
echo $x;
"#;
    assert_eq!(compile_and_run(source), "3");
}

/// Verifies extract() works inside a function scope, importing into the local symbol table.
#[test]
fn test_extract_inside_function_imports_locals() {
    let source = r#"<?php
function fill(): int {
    $count = extract(["a" => 10, "b" => 20]);
    return $count + $a + $b;
}
echo fill();
"#;
    assert_eq!(compile_and_run(source), "32");
}

/// Verifies EXTR_REFS imports the value; the imported name currently does NOT alias the array
/// element (by-value import, tracked as a follow-up bead for true reference semantics).
#[test]
fn test_extract_refs_imports_values() {
    let source = r#"<?php
$a = ["x" => 1];
$count = extract($a, EXTR_REFS);
echo $count, "|", $x;
"#;
    assert_eq!(compile_and_run(source), "1|1");
}

/// Verifies a "this" key raises php-src's catchable Error under the default mode.
#[test]
fn test_extract_this_key_raises_error() {
    let err = compile_and_run_expect_failure(r#"<?php extract(["this" => 1]);"#);
    assert!(err.contains("Cannot re-assign $this"), "{}", err);
}

/// Verifies an unknown extract type byte raises php-src's ValueError.
#[test]
fn test_extract_invalid_flags_raise_value_error() {
    let err = compile_and_run_expect_failure(r#"<?php extract([], 99);"#);
    assert!(
        err.contains("extract(): Argument #2 ($flags) must be a valid extract type"),
        "{}",
        err
    );
}

/// Verifies the prefixing modes require the prefix argument, like php-src.
#[test]
fn test_extract_prefix_mode_requires_prefix_argument() {
    let err = compile_and_run_expect_failure(r#"<?php extract(["x" => 1], EXTR_PREFIX_ALL);"#);
    assert!(
        err.contains("extract(): Argument #3 ($prefix) is required when using this extract type"),
        "{}",
        err
    );
}

/// Verifies a non-empty prefix must be a valid identifier, like php-src.
#[test]
fn test_extract_invalid_prefix_raises_value_error() {
    let err = compile_and_run_expect_failure(r#"<?php extract(["x" => 1], EXTR_PREFIX_ALL, "1bad");"#);
    assert!(
        err.contains("extract(): Argument #3 ($prefix) must be a valid identifier"),
        "{}",
        err
    );
}

/// Verifies compact() reads named variables from the current scope into an assoc array.
#[test]
fn test_compact_string_names() {
    let source = r#"<?php
$x = 1;
$y = "two";
$r = compact("x", "y");
echo json_encode($r);
"#;
    assert_eq!(compile_and_run(source), "{\"x\":1,\"y\":\"two\"}");
}

/// Verifies compact() accepts an array of names.
#[test]
fn test_compact_array_of_names() {
    let source = r#"<?php
$x = 1;
$y = 2;
$r = compact(["x", "y"]);
echo json_encode($r);
"#;
    assert_eq!(compile_and_run(source), "{\"x\":1,\"y\":2}");
}

/// Verifies compact() recurses into nested arrays of names.
#[test]
fn test_compact_nested_arrays() {
    let source = r#"<?php
$x = 1;
$y = 2;
$z = 3;
$r = compact([["x"], ["y", ["z"]]]);
echo json_encode($r);
"#;
    assert_eq!(compile_and_run(source), "{\"x\":1,\"y\":2,\"z\":3}");
}

/// Verifies compact() skips undefined names with php-src's warning on stderr.
#[test]
fn test_compact_undefined_name_warns_and_is_skipped() {
    let source = r#"<?php
$x = 1;
$r = compact("x", "missing");
echo json_encode($r);
"#;
    let out = compile_and_run_with_heap_debug(source);
    assert!(out.success, "stdout={:?} stderr={}", out.stdout, out.stderr);
    assert_eq!(out.stdout, "{\"x\":1}");
    assert!(
        out.stderr.contains("Warning: Undefined variable $missing"),
        "{}",
        out.stderr
    );
    assert!(out.stderr.contains("HEAP DEBUG: leak summary: clean"), "{}", out.stderr);
}

/// Verifies compact() warns when an argument is neither a string nor an array of strings.
#[test]
fn test_compact_scalar_argument_warns() {
    let source = r#"<?php
$x = 1;
$r = compact("x", 42);
echo json_encode($r);
"#;
    let out = compile_and_run_with_heap_debug(source);
    assert!(out.success, "stdout={:?} stderr={}", out.stdout, out.stderr);
    assert_eq!(out.stdout, "{\"x\":1}");
    assert!(
        out.stderr.contains("Warning: compact(): Argument #2 must be string or array of strings, int given"),
        "{}",
        out.stderr
    );
    assert!(out.stderr.contains("HEAP DEBUG: leak summary: clean"), "{}", out.stderr);
}

/// Verifies compact() reads function locals through the dynamic scope.
#[test]
fn test_compact_inside_function_reads_locals() {
    let source = r#"<?php
function grab(): string {
    $a = 5;
    $b = "six";
    return json_encode(compact("a", "b"));
}
echo grab();
"#;
    assert_eq!(compile_and_run(source), "{\"a\":5,\"b\":\"six\"}");
}

/// Verifies compact() imports values, not references: later writes to the variable do not
/// mutate the result (php-src copies the dereferenced value).
#[test]
fn test_compact_copies_values() {
    let source = r#"<?php
$x = 1;
$r = compact("x");
$x = 99;
echo json_encode($r), "|", $x;
"#;
    assert_eq!(compile_and_run(source), "{\"x\":1}|99");
}

/// Verifies extract() and compact() round-trip through the dynamic scope without leaking:
/// the heap-debug build asserts a clean leak summary for the imported name copies.
#[test]
fn test_extract_compact_roundtrip_heap_debug_clean() {
    let source = r#"<?php
$vars = ["a" => 1, "b" => "two"];
extract($vars);
$b = "changed";
$r = compact("a", "b");
echo json_encode($r);
"#;
    let out = compile_and_run_with_heap_debug(source);
    assert!(out.success, "stdout={:?} stderr={}", out.stdout, out.stderr);
    assert_eq!(out.stdout, "{\"a\":1,\"b\":\"changed\"}");
    assert!(
        out.stderr.contains("HEAP DEBUG: leak summary: clean"),
        "{}",
        out.stderr
    );
}

/// Returns the generated assembly body for one runtime helper label.
fn runtime_asm_function<'a>(asm: &'a str, label: &str) -> &'a str {
    let marker = format!("{label}:");
    let start = asm
        .find(&marker)
        .unwrap_or_else(|| panic!("missing assembly label {label}"));
    let rest = &asm[start..];
    let end = rest.find("\n\n").unwrap_or(rest.len());
    &rest[..end]
}

/// Returns the scope-only runtime features: extract()/compact() programs link no interpreter
/// bridge, so the core runtime emits its own eval-scope helpers (including the asm setter).
fn scope_only_features() -> elephc::codegen::RuntimeFeatures {
    elephc::codegen::RuntimeFeatures {
        eval_bridge: false,
        ..elephc::codegen::RuntimeFeatures::all()
    }
}

/// Assembles one runtime text with clang's cross target, skipping when clang is unavailable.
fn assert_assembles_with_clang(assembly: &str, clang_target: &str) {
    use std::io::Write;
    use std::process::{Command, Stdio};
    let mut assembler = match Command::new("clang")
        .args(["-target", clang_target, "-c", "-x", "assembler", "-", "-o", "/dev/null"])
        .stdin(Stdio::piped())
        .stderr(Stdio::piped())
        .spawn()
    {
        Ok(assembler) => assembler,
        Err(error) if error.kind() == std::io::ErrorKind::NotFound => return,
        Err(error) => panic!("could not start clang: {error}"),
    };
    let written = assembler
        .stdin
        .take()
        .expect("stdin")
        .write_all(assembly.as_bytes());
    let output = assembler.wait_with_output().expect("clang output");
    written.expect("write assembly to clang");
    assert!(
        output.status.success(),
        "clang -target {clang_target} rejected the runtime: {}",
        String::from_utf8_lossy(&output.stderr)
    );
}

/// Verifies the linux-x86_64 scope-only runtime carries the extract reload access-mask marking
/// and the scope setter's lease contract, and that clang accepts the emitted text. The x86_64
/// walkers cannot be executed from an aarch64 host, so this asserts on the emitted text and
/// cross-assembles it (same pattern as `arrays::allocation_guards`).
#[test]
fn test_x86_64_runtime_extract_marks_reload_access_mask() {
    let target = Target::parse("linux-x86_64").expect("linux-x86_64 is a supported target");
    let runtime_asm =
        elephc::codegen::generate_runtime_with_features(8_388_608, target, scope_only_features());
    let entry = runtime_asm_function(&runtime_asm, "__rt_extract_entry");
    for expected in [
        "__rt_extract_entry_mask_loop:",
        "imul rax, r8",
        "shl rdi, cl",
        "mov QWORD PTR [r10], r11",
        "__rt_extract_entry_return1_nofree:",
    ] {
        assert!(
            entry.contains(expected),
            "x86_64 __rt_extract_entry missing {expected}"
        );
    }
    let walker = runtime_asm_function(&runtime_asm, "__rt_extract");
    assert!(
        walker.contains("mov rsi, QWORD PTR [rbp - 48]"),
        "x86_64 __rt_extract missing the reload access-mask slot argument"
    );
    let setter = runtime_asm_function(&runtime_asm, "__elephc_eval_scope_set");
    assert!(
        !setter.contains("cmp rax, QWORD PTR [rbp - 32]"),
        "x86_64 scope setter still skips the same-pointer lease release"
    );
    assert!(
        setter.contains("call __rt_decref_mixed"),
        "x86_64 scope setter lost the replaced-cell release"
    );
    assert_assembles_with_clang(&runtime_asm, "x86_64-linux-gnu");
}

/// Verifies the AArch64 scope-only scope setter retires the former owned cell on every update:
/// the same-pointer skip orphaned one lease per republish (eval(); eval(); leaked a Mixed cell).
#[test]
fn test_aarch64_runtime_scope_setter_retires_replaced_cell() {
    let target = Target::parse("linux-aarch64").expect("linux-aarch64 is a supported target");
    let runtime_asm =
        elephc::codegen::generate_runtime_with_features(8_388_608, target, scope_only_features());
    let setter = runtime_asm_function(&runtime_asm, "__elephc_eval_scope_set");
    assert!(
        !setter.contains("cmp x0, x22"),
        "AArch64 scope setter still skips the same-pointer lease release"
    );
    assert!(
        setter.contains("bl __rt_decref_mixed"),
        "AArch64 scope setter lost the replaced-cell release"
    );
    let entry = runtime_asm_function(&runtime_asm, "__rt_extract_entry");
    for expected in [
        "__rt_extract_entry_mask_loop:",
        "lsl x13, x14, x13",
        "str x10, [x28]",
        "__rt_extract_entry_return1_nofree:",
    ] {
        assert!(
            entry.contains(expected),
            "AArch64 __rt_extract_entry missing {expected}"
        );
    }
    assert_assembles_with_clang(&runtime_asm, "arm64-linux-gnu");
}
