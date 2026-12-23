//! Purpose:
//! Regression coverage for float arithmetic and int-to-float conversion that read and write
//! register-allocated float homes in place instead of bouncing through the scratch registers.
//!
//! Called from:
//! - `cargo test --test codegen_tests_core optimizer::float_register_homes`.
//!
//! Key details:
//! - Runtime inputs (`$argc`) keep the arithmetic out of AST folding; expected outputs come
//!   from a real PHP run and cover operand order of `-` and `/` and int-to-float promotion.
//! - Assembly assertions emit Linux targets (host independent): the AArch64 loop of a float
//!   accumulator has no register-to-register `fmov`, and x86_64 keeps its two-operand form
//!   without a scratch round trip for register-allocated operands.

use super::*;

/// Float chains, operand-order probes and int-to-float conversions with runtime inputs.
const SOURCE: &str = r#"<?php
function chain(int $n): float {
    $a = 1.5 * $n;
    $b = 0.25 + $n;
    $s = 0.0;
    for ($i = 0; $i < $n; $i++) {
        $x = $i * 0.5;
        $s = $s + $x * $a - $b;
        $t = $a - $b;
        $u = $b - $a;
        $s += $t * $u;
        $s -= $x / ($b + 1.0);
        $s = $x - $s * 0.001;
    }
    return $s;
}
function order(float $a, float $b): string {
    return ($a - $b) . '|' . ($b - $a) . '|' . ($a / $b) . '|' . ($b / $a) . '|' . ($a * $b + $a) . '|' . ($b * $a - $b);
}
function convert(int $n): float {
    $s = 0.0;
    for ($i = -$n; $i < $n; $i++) { $s += $i; $s -= $i * 2; $s += $n; }
    return $s;
}
echo chain($argc * 10), "\n", order($argc * 7.5, $argc * 2.0 + 0.5), "\n", convert($argc * 9), "\n";
"#;

/// The accumulator loop of the micro-benchmark that motivated the in-place float lowering.
const SUM_SOURCE: &str = r#"<?php
function sum(int $n): float { $s = 0.0; for ($i = 0; $i < $n; $i++) { $s += $i * 0.5; } return $s; }
echo sum($argc * 1000), "\n";
"#;

/// Emits one function's assembly for a target, between its stable `@fn` markers.
fn function_assembly(source: &str, target: &str, name: &str) -> String {
    let dir = make_cli_test_dir("elephc_float_register_homes");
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
    let end = start + assembly[start..].find(&format!("@endfn name={name}")).expect("function end marker");
    assembly[start..end].to_string()
}

/// Whether a line is an AArch64 `fmov dN, dM` register-to-register float copy.
fn is_aarch64_float_copy(line: &str) -> bool {
    let line = line.trim();
    line.strip_prefix("fmov d")
        .is_some_and(|rest| rest.split_once(", d").is_some())
}

/// Optimized and unoptimized builds print what PHP prints for the float chains.
#[test]
fn test_float_register_homes_match_php_results() {
    let expected = "4.4617428095825\n5|-5|3|0.33333333333333|26.25|16.25\n171\n";
    for optimized in [true, false] {
        let dir = make_cli_test_dir("elephc_float_register_homes_run");
        let path = dir.join("main.php");
        fs::write(&path, SOURCE).unwrap();
        let mut command = elephc_cli_command(&dir);
        if !optimized {
            command.arg("--no-ir-opt");
        }
        let compiled = command.arg(&path).output().unwrap();
        assert!(compiled.status.success(), "{}", String::from_utf8_lossy(&compiled.stderr));
        let output = run_binary(&path.with_extension(""), &dir);
        assert_eq!(String::from_utf8_lossy(&output.stdout), expected, "optimized={optimized}");
    }
}

/// The AArch64 accumulator loop converts, multiplies and adds in float homes with no `fmov`
/// copies and no int-register round trip before `scvtf`.
#[test]
fn test_float_accumulator_loop_has_no_aarch64_float_copies() {
    for target in ["linux-aarch64", "macos-aarch64"] {
        let asm = function_assembly(SUM_SOURCE, target, "sum");
        let body = named_block(&asm, "for.body");
        assert!(!body.lines().any(is_aarch64_float_copy), "{target}: {body}");
        assert!(!body.contains("scvtf d0, x0"), "{target}: {body}");
        assert!(body.contains("fmul d"), "{target}: {body}");
    }
}

/// The x86_64 accumulator loop converts from the counter's register and updates the float
/// accumulator in its home, without moving the sum through the scratch registers.
#[test]
fn test_float_accumulator_loop_updates_x86_64_homes_in_place() {
    let asm = function_assembly(SUM_SOURCE, "linux-x86_64", "sum");
    let body = named_block(&asm, "for.body");
    assert!(!body.contains("cvtsi2sd xmm0, rax"), "{body}");
    assert!(!body.contains("movsd xmm0, xmm1"), "{body}");
    assert!(body.contains("addsd xmm"), "{body}");
}

/// Returns one named EIR block of a function's assembly.
fn named_block<'a>(assembly: &'a str, name: &str) -> &'a str {
    let marker = format!("@block name={name}");
    let tail = assembly.split_once(&marker).unwrap_or_else(|| panic!("missing block {name}: {assembly}")).1;
    tail.split_once("@block name=").map_or(tail, |(block, _)| block)
}
