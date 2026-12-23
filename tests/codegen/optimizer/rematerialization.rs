//! Purpose:
//! Executes constant rematerialization and immediate operand regressions.
//!
//! Called from:
//! - `cargo test --test codegen_tests_core rematerialization`.
//!
//! Key details:
//! - Runtime argc prevents constant folding of tested operations.
//! - Both optimizer modes and both allocation strategies must agree.

use super::*;

/// Owns the source and outputs of a CLI fixture, cleaning them even on a failed assertion.
struct Fixture(crate::support::TestDir);

impl Fixture {
    /// Writes source into a fresh test directory.
    fn new(source: &str) -> Self {
        let fixture = Self(make_cli_test_dir("elephc_rematerialization"));
        fs::write(fixture.0.join("main.php"), source).unwrap();
        fixture
    }

    /// Compiles with explicit optimization and register-allocation policies.
    fn compile(&self, optimized: bool, linear: bool, extra: &[&str]) -> std::process::Output {
        let output = elephc_cli_command(&self.0)
            .args(["--target", target().as_str()])
            .arg(if optimized { "--ir-opt=on" } else { "--ir-opt=off" })
            .arg(if linear { "--regalloc=linear" } else { "--regalloc=stack" })
            .args(extra).arg(self.0.join("main.php")).output().unwrap();
        assert!(output.status.success(), "{}", String::from_utf8_lossy(&output.stderr));
        output
    }

    /// Runs the executable with zero or one additional argument.
    fn run(&self, extra: bool) -> String {
        let args: &[&str] = if extra { &["extra"] } else { &[] };
        let output = run_binary_with_args(&self.0.join("main"), &self.0, args);
        assert!(output.status.success(), "{}", String::from_utf8_lossy(&output.stderr));
        String::from_utf8(output.stdout).unwrap()
    }
}


/// Wide masks, signed boundaries, and reversed comparisons preserve every integer bit.
#[test]
fn test_rematerialization_integer_boundaries_all_modes() {
    let constants = [0i64, 1, -1, 4095, 4096, 4097, 4095 << 12, -4096,
        i32::MIN as i64, i32::MAX as i64, 1 << 31, 0xffff_ffff,
        0x00ff_00ff_00ff_00ff, 0x1234_5678_9abc_def0, i64::MIN, i64::MAX];
    let mut source = String::from("<?php\n$x = (int) ($argc - 4);\n");
    for n in constants {
        let literal = if n == i64::MIN { "PHP_INT_MIN".to_owned() } else { n.to_string() };
        source.push_str(&format!(
            "echo ($x & {literal}), ':', ($x | {literal}), ':', ($x ^ {literal}), ':', \
             ({literal} < $x ? 1 : 0), ':', ($x <= {literal} ? 1 : 0), ':', \
             ({literal} > $x ? 1 : 0), ':', ($x >= {literal} ? 1 : 0), ':', \
             ({literal} == $x ? 1 : 0), ':', ($x != {literal} ? 1 : 0), \"\\n\";\n"));
    }
    let fixture = Fixture::new(&source);
    for optimized in [false, true] {
        for linear in [false, true] {
            fixture.compile(optimized, linear, &[]);
            for extra in [false, true] {
                let x = if extra { -2 } else { -3 };
                let expected: String = constants.iter().map(|&n| format!("{}:{}:{}:{}:{}:{}:{}:{}:{}\n",
                    x & n, x | n, x ^ n, i32::from(n < x), i32::from(x <= n),
                    i32::from(n > x), i32::from(x >= n), i32::from(n == x), i32::from(x != n))).collect();
                assert_eq!(fixture.run(extra), expected, "optimized={optimized}, linear={linear}");
            }
        }
    }
}

/// Immediate arithmetic retains PHP's checked overflow conversion and operand order.
#[test]
fn test_rematerialization_arithmetic_and_overflow() {
    let fixture = Fixture::new(r#"<?php
$x = (int) ($argc - 4);
echo (int) ($x + 4096), ':', (int) (4096 + $x), ':', (int) ($x - -4096), ':', (int) (4096 - $x), ':', (int) ($x * 3), "\n";
$maximum = (int) (PHP_INT_MAX - ($argc - 1));
$minimum = (int) (PHP_INT_MIN + ($argc - 1));
echo (int) ($maximum + 1), ':', (int) (1 + $maximum), ':', (int) ($minimum - 1), ':', (int) ($minimum * -1), "\n";
"#);
    for optimized in [false, true] {
        for linear in [false, true] {
            fixture.compile(optimized, linear, &[]);
            assert_eq!(fixture.run(false), "4093:4093:4093:4099:-9\n-9223372036854775808:-9223372036854775808:-9223372036854775808:-9223372036854775808\n");
        }
    }
}

/// Register arithmetic takes the single-branch fast path or preserves overflow conversion.
#[test]
fn test_rematerialization_checked_register_overflow_and_sum() {
    let fixture = Fixture::new(r#"<?php
$sum = 0;
for ($i = 0; $i < ($argc + 31); $i++) { $sum = (int) ($sum + $i); }
$negative = (int) (-$argc);
echo $sum, ':', (int) (PHP_INT_MAX + $argc), ':', (int) (PHP_INT_MIN - $argc), ':', (int) (PHP_INT_MIN * $negative), "\n";
"#);
    for optimized in [false, true] {
        for linear in [false, true] {
            fixture.compile(optimized, linear, &[]);
            assert_eq!(fixture.run(false), "496:-9223372036854775808:-9223372036854775808:-9223372036854775808\n");
        }
    }
}

/// Constants survive loop edges, calls, branches, exception handlers, and float operations.
#[test]
fn test_rematerialization_control_flow_and_scalar_kinds() {
    let fixture = Fixture::new(r#"<?php
function identity(float $x): float { return $x; }
$sum = 0;
for ($i = 0; $i < ($argc + 3); $i++) {
    $sum = (int) (($sum + 4096) & 65535);
    if (($i & 1) == 0) { $sum = (int) ($sum ^ 0x123456789abcdef0); }
}
echo $sum, ':', fdiv(1.0, identity(-0.0)) < 0.0 ? 'negzero' : 'bad', ':';
$float = identity(1.25);
echo $float + 2.5, ':', true ? 'true' : 'bad', ':';
$value = $argc > 1 ? null : 9;
echo $value === null ? 'null' : 'value', ':';
try { if ($argc > 0) { throw new Exception('ok'); } }
catch (Exception $e) { echo (int) ($argc + 4096); }
"#);
    for optimized in [false, true] {
        for linear in [false, true] {
            fixture.compile(optimized, linear, &[]);
            for extra in [false, true] {
                let argc = if extra { 2 } else { 1 };
                let mut sum = 0i64;
                for i in 0..argc + 3 {
                    sum = (sum + 4096) & 65535;
                    if i & 1 == 0 { sum ^= 0x1234_5678_9abc_def0; }
                }
                assert_eq!(fixture.run(extra), format!("{sum}:negzero:3.75:true:{}:{}",
                    if extra { "null" } else { "value" }, argc + 4096));
            }
        }
    }
}

/// The example's sampling loop as a library export: a static library does not emit top-level
/// script code, so the iOS targets need the loop inside an exported function.
const EXPORTED_SAMPLING_LOOP: &str = r#"<?php
#[Export]
function sample_checksum(int $input): int {
    $seed = $input & 255;
    $checksum = 0;
    for ($sample = 0; $sample < 8; $sample++) {
        $reading = ($seed + $sample) & 255;
        $checksum = ($checksum + ($reading * 31) + 4096) & 65535;
    }
    return $checksum;
}
"#;

/// Returns the assembly of one function, so runtime and synthetic helpers cannot satisfy
/// an assertion about the sampling loop.
fn function_assembly<'a>(asm: &'a str, name: &str) -> &'a str {
    let start = asm.find(&format!("@fn name={name} "))
        .unwrap_or_else(|| panic!("no function {name}: {asm}"));
    let body = &asm[start..];
    let end = body.find(&format!("@endfn name={name}"))
        .unwrap_or_else(|| panic!("unterminated function {name}: {body}"));
    &body[..end]
}

/// Whether some `mnemonic` instruction takes `immediate` as its last operand.
fn has_immediate_operand(asm: &str, mnemonic: &str, operands: usize, immediate: &str) -> bool {
    asm.lines().any(|line| {
        let mut words = line.split_whitespace();
        words.next() == Some(mnemonic) && words.nth(operands - 1) == Some(immediate)
    })
}

/// The example demonstrates immediate loop bounds and masks on each supported emitter.
#[test]
fn test_rematerialization_example_and_target_assembly() {
    let fixture = Fixture::new(include_str!("../../../examples/constant-rematerialization/main.php"));
    for optimized in [false, true] {
        fixture.compile(optimized, true, &[]);
        assert_eq!(fixture.run(false), "samples=8; checksum=33884\n");
    }
    for target in ["macos-aarch64", "ios-arm64", "ios-sim-arm64", "linux-aarch64", "linux-x86_64"] {
        let ios = target.starts_with("ios-");
        let mut options = vec!["--emit-asm", "--target", target];
        if ios {
            options.extend(["--emit", "staticlib"]);
            fs::write(fixture.0.join("main.php"), EXPORTED_SAMPLING_LOOP).unwrap();
        } else {
            let example = include_str!("../../../examples/constant-rematerialization/main.php");
            fs::write(fixture.0.join("main.php"), example).unwrap();
        }
        fixture.compile(true, true, &options);
        let asm = fs::read_to_string(fixture.0.join("main.s")).unwrap();
        let body = function_assembly(&asm, if ios { "sample_checksum" } else { "{main}" });
        let arm = target != "linux-x86_64";
        let (operands, masks, bound) = if arm {
            (3, ["#0xff", "#0xffff"], "#8")
        } else {
            (2, ["255", "65535"], "8")
        };
        for mask in masks {
            assert!(has_immediate_operand(body, "and", operands, mask), "{target} {mask}: {body}");
        }
        assert!(has_immediate_operand(body, "cmp", 2, bound), "{target}: {body}");
    }
}
