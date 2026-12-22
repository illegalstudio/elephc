//! Purpose:
//! Regression coverage for property reads through `$this`, which skip the null-receiver guard
//! that reads through any other class-typed value keep.
//!
//! Called from:
//! - `cargo test --test codegen_tests_core optimizer::this_property_reads`.
//!
//! Key details:
//! - Runtime inputs (`$argc`) keep the loops out of AST folding; expected output comes from a
//!   real `php` run.
//! - Assembly assertions emit the three Linux/macOS targets (host independent) and look for the
//!   `prop_get_null_receiver` label, which only the guarded read emits.
//! - Reads through a missed array element must still warn and yield null.

use super::*;

/// A method reading `$this->x` in a loop, a function reading `$p->x` on a parameter, a nullsafe
/// `$this?->x`, and null receivers coming from missed element reads.
const SOURCE: &str = r#"<?php
final class P {
    public function __construct(public int $x) {}
    public function total(int $n): int {
        $s = 0;
        for ($i = 0; $i < $n; $i++) { $s += $this->x; }
        return $s;
    }
    public function maybe(?P $other): ?int { return $this?->x + 1; }
}
function readParam(P $p, int $n): int {
    $s = 0;
    for ($i = 0; $i < $n; $i++) { $s += $p->x; }
    return $s;
}
$p = new P(3);
echo $p->total($argc * 7), "\n";
echo readParam($p, $argc * 5), "\n";
echo $p->maybe(null), "\n";
$a = [new P(1)];
$q = $a[$argc + 5] ?? null;
var_dump($q);
echo $a[$argc + 5]->x ?? 'none', "\n";
var_dump($a[$argc + 5]->x);
"#;

/// Emits one function's assembly for a target, between its stable `@fn` markers.
fn function_assembly(source: &str, target: &str, name: &str) -> String {
    let dir = make_cli_test_dir("elephc_this_property_reads");
    let php_path = dir.join("main.php");
    fs::write(&php_path, source).expect("write PHP fixture");
    let output = elephc_cli_command(&dir)
        .args(["--emit-asm", "--target", target])
        .arg(&php_path)
        .output()
        .expect("emit target assembly");
    assert!(output.status.success(), "{target}: {}", String::from_utf8_lossy(&output.stderr));
    let assembly = fs::read_to_string(php_path.with_extension("s")).expect("read target assembly");
    let start = assembly.find(&format!("@fn name={name} ")).expect("function start marker");
    let end = start + assembly[start..].find("@endfn name=").expect("function end marker");
    assembly[start..end].to_string()
}

/// Output and diagnostics match PHP: sums through `$this` and a parameter, the nullsafe read on
/// `$this`, and the warning plus null for a read through a missed element.
#[test]
fn test_this_property_reads_match_php_and_null_receivers_still_warn() {
    let out = compile_and_run_capture(SOURCE);
    assert!(out.success, "program crashed: {}", out.stderr);
    assert_eq!(out.stdout, "21\n15\n4\nNULL\nnone\nNULL\n");
    assert_eq!(out.stderr.matches("Warning: Undefined array key 6").count(), 1, "{}", out.stderr);
    assert_eq!(
        out.stderr.matches("Warning: Attempt to read property \"x\" on null").count(),
        1,
        "{}",
        out.stderr
    );
}

/// `$this->x` in a method has no null-receiver guard on any target, while the same read through
/// a parameter keeps it.
#[test]
fn test_this_property_read_has_no_null_receiver_guard() {
    for target in ["linux-aarch64", "macos-aarch64", "linux-x86_64"] {
        let method = function_assembly(SOURCE, target, "P::total");
        assert!(!method.contains("prop_get_null_receiver"), "{target}: {method}");
        let param = function_assembly(SOURCE, target, "readParam");
        assert!(param.contains("prop_get_null_receiver"), "{target}: {param}");
    }
}
