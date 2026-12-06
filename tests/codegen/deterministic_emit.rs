//! Purpose:
//! Integration coverage that compiling one program twice gives byte-identical output.
//!
//! Called from:
//! - `cargo test` through Rust's test harness.
//!
//! Key details:
//! - Each build is a separate `elephc` process, so the per-process hash seeds differ.
//! - Every run compiles the same file in the same directory: the emitted listing embeds the
//!   script path, so a fresh directory per run would differ for an unrelated reason.
//! - The first fixture reaches the code that builds one constructor thunk per class: a map
//!   order leaking there renumbers every later global label.
//! - The second keeps every injected prelude function, which the checker resolves after the
//!   top level in the order it walks them.

use crate::support::*;

/// Dynamic `new` over several classes with defaulted constructors.
const DYNAMIC_NEW_FIXTURE: &str = r#"<?php
class A1 { public function __construct(public int $x = 1, public int $y = 2) {} }
class A2 { public function __construct(public int $x = 1, public int $y = 2) {} }
class A3 { public function __construct(public int $x = 1, public int $y = 2) {} }
class A4 { public function __construct(public int $x = 1, public int $y = 2) {} }
class A5 { public function __construct(public int $x = 1, public int $y = 2) {} }
class A6 { public function __construct(public int $x = 1, public int $y = 2) {} }
class A7 { public function __construct(public int $x = 1, public int $y = 2) {} }
class A8 { public function __construct(public int $x = 1, public int $y = 2) {} }
$name = $argc > 5 ? "A1" : "A2";
$object = new $name(3);
echo $object->x, "\n";
"#;

/// `function_exists()` on an opaque name keeps every injected prelude function.
const PRELUDE_RESOLUTION_FIXTURE: &str =
    "<?php\necho function_exists($argv[1] ?? 'strlen') ? 'y' : 'n';\n";

/// Compiles `source` in `runs` separate processes with `args` and returns the distinct outputs.
///
/// `read_output` maps the finished process and the source path to the text compared: the
/// assembly file for `--emit-asm`, the standard output for `--emit-ir`.
fn distinct_outputs(
    label: &str,
    source: &str,
    args: &[&str],
    runs: usize,
    read_output: fn(&std::process::Output, &std::path::Path) -> String,
) -> Vec<String> {
    let dir = make_cli_test_dir(label);
    let php_path = dir.join("main.php");
    fs::write(&php_path, source).expect("write determinism fixture");
    let mut outputs: Vec<String> = Vec::new();
    for _ in 0..runs {
        let output = elephc_cli_command(&dir)
            .args(args)
            .arg(&php_path)
            .output()
            .expect("run elephc build");
        assert!(
            output.status.success(),
            "{label}: build failed:\n{}",
            String::from_utf8_lossy(&output.stderr)
        );
        let text = read_output(&output, &php_path);
        if !outputs.contains(&text) {
            outputs.push(text);
        }
    }
    let _ = fs::remove_dir_all(dir);
    outputs
}

/// Prelude functions resolved after the top level must type their generic `array` parameters
/// the same way in every process: the first call site seen decides the specialization, so the
/// order functions are resolved in must not follow a randomly seeded hash map.
#[test]
fn test_cli_emit_ir_is_identical_across_processes_for_prelude_resolution() {
    let outputs = distinct_outputs(
        "elephc_deterministic_ir",
        PRELUDE_RESOLUTION_FIXTURE,
        &["--emit-ir", "--ir-opt=off"],
        5,
        |output, _| String::from_utf8_lossy(&output.stdout).into_owned(),
    );
    assert_eq!(outputs.len(), 1, "five builds of one program gave {} different EIR listings; {}", outputs.len(), first_difference(&outputs));
}

/// Two separate compiler processes must emit the same assembly for a dynamic-`new` program.
#[test]
fn test_cli_emit_asm_is_identical_across_processes_for_dynamic_new() {
    let outputs = distinct_outputs(
        "elephc_deterministic_emit",
        DYNAMIC_NEW_FIXTURE,
        &["--emit-asm"],
        4,
        |_, php_path| fs::read_to_string(php_path.with_extension("s")).expect("read assembly"),
    );
    assert_eq!(outputs.len(), 1, "four builds of one program gave {} different listings; {}", outputs.len(), first_difference(&outputs));
}

/// `function_exists()` on an opaque name enumerates every extern declaration at run time, and
/// `filter_var()` pulls the filter bridge's externs in, so the string pool holds their names.
const EXTERN_POOL_FIXTURE: &str = "<?php\n\
echo function_exists($argv[1] ?? 'strlen') ? \"yes\" : \"no\", \"\\n\";\n\
echo json_encode(filter_var(\"12\", FILTER_VALIDATE_INT)), \"\\n\";\n";

/// Extern function names are interned in the string pool in declaration-list order, so that
/// list must not follow a randomly seeded hash map: the assembly must match across processes.
#[test]
fn test_cli_emit_asm_is_identical_across_processes_for_extern_name_pool() {
    let outputs = distinct_outputs(
        "elephc_deterministic_extern_pool",
        EXTERN_POOL_FIXTURE,
        &["--emit-asm"],
        4,
        |_, php_path| fs::read_to_string(php_path.with_extension("s")).expect("read assembly"),
    );
    assert_eq!(outputs.len(), 1, "four builds of one program gave {} different listings; {}", outputs.len(), first_difference(&outputs));
}

/// Names the first line where the first two distinct listings disagree, for the failure message.
fn first_difference(outputs: &[String]) -> String {
    let [first, second, ..] = outputs else { return String::new() };
    for (index, (a, b)) in first.lines().zip(second.lines()).enumerate() {
        if a != b {
            return format!("first difference at line {}: {a:?} vs {b:?}", index + 1);
        }
    }
    format!("line counts differ: {} vs {}", first.lines().count(), second.lines().count())
}
