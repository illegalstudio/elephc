//! Purpose:
//! Checks which `float` array element reads lower to a raw `F64` and which stay boxed.
//!
//! Called from:
//! - `crate::ir_lower::tests`.
//!
//! Key details:
//! - A raw read yields `0.0` for a missing key, so it is allowed only where float arithmetic
//!   consumes it. Every use that can observe PHP's `null` must keep the boxed result.
//! - Each target lowers and generates assembly for the same module.

use crate::codegen::platform::Target;
use crate::ir::{IrType, Op};
use crate::types::PhpType;
use std::path::Path;

/// Targets that must agree on the representation.
const TARGETS: [&str; 5] =
    ["macos-aarch64", "ios-arm64", "ios-sim-arm64", "linux-aarch64", "linux-x86_64"];

/// Lowers `body` as `probe()` for every target and returns the result types of its element reads.
fn read_types(body: &str) -> Vec<PhpType> {
    let source = format!(
        "<?php\nfunction probe(int $n): void {{\n\
         $a = []; $b = []; for ($i = 0; $i < $n; $i++) {{ $a[] = $i * 0.5; $b[] = $i * 0.25; }}\n\
         {body}\n}}\nprobe($argc + 2);\n"
    );
    let mut all = Vec::new();
    for target in TARGETS {
        let module = super::lower_source_at_for_target(
            &source, Path::new("main.php"), Path::new("."), Target::parse(target).unwrap(),
        );
        let function = module.functions.iter().find(|function| function.name == "probe")
            .expect("fixture must lower probe");
        let reads = function.instructions.iter()
            .filter(|inst| inst.op == Op::ArrayGet)
            .map(|inst| {
                let raw = inst.result_type == IrType::F64;
                assert_eq!(raw, inst.result_php_type == PhpType::Float, "{target}");
                inst.result_php_type.clone()
            })
            .collect::<Vec<_>>();
        crate::codegen::generate_user_asm_from_ir(&module, false, false).unwrap();
        if target == TARGETS[0] {
            all = reads;
        } else {
            assert_eq!(all, reads, "{target}");
        }
    }
    all
}

/// Float arithmetic consumes these reads, so none of them allocates a box.
#[test]
fn float_arithmetic_keeps_element_reads_raw_on_all_targets() {
    for body in [
        "for ($i = 0; $i < $n; $i++) { $a[$i] = $a[$i] * 0.999 + $b[$i]; } var_dump($a);",
        "$s = 0.0; for ($r = 0; $r < $n; $r++) { for ($i = 0; $i < $n; $i++) { $s += $a[$i] * $b[$i]; } } echo $s;",
        "echo 1.0 - $a[$n], $a[$n] / 2.0, (float) $a[$n];",
    ] {
        let reads = read_types(body);
        assert!(!reads.is_empty(), "{body}");
        assert!(reads.iter().all(|ty| *ty == PhpType::Float), "{body}: {reads:?}");
    }
}

/// These uses can see the `null` of a missing key, or an `int(0)` product of two, and stay boxed.
#[test]
fn null_observing_float_reads_stay_boxed_on_all_targets() {
    for body in [
        "var_dump($a[$n]);",
        "var_dump($a[$n] === null, $a[$n] < -1.0);",
        "var_dump($a[$n] * $b[$n]);",
        "var_dump($a[$n] + $n);",
        "$x = $a[$n]; var_dump($x);",
    ] {
        let reads = read_types(body);
        assert!(!reads.is_empty(), "{body}");
        assert!(reads.iter().all(|ty| *ty == PhpType::Mixed), "{body}: {reads:?}");
    }
}

/// A float divided, added, subtracted or multiplied by checked integer arithmetic is a float.
#[test]
fn float_beside_checked_integer_arithmetic_is_a_float_on_all_targets() {
    let source = r#"<?php
function probe(int $n): void {
    var_dump(1.0 / ($n + 1), ($n * 2) + 0.5, 1.5 * ($n - 1), 10.0 - ($n + 3));
}
probe($argc);
"#;
    for target in TARGETS {
        let module = super::lower_source_at_for_target(
            source, Path::new("main.php"), Path::new("."), Target::parse(target).unwrap(),
        );
        let function = module.functions.iter().find(|function| function.name == "probe")
            .expect("fixture must lower probe");
        let ops = function.instructions.iter().map(|inst| inst.op).collect::<Vec<_>>();
        for op in [Op::FDiv, Op::FAdd, Op::FMul, Op::FSub] {
            assert!(ops.contains(&op), "{target}: missing {op:?}");
        }
        assert!(!ops.contains(&Op::MixedNumericBinop), "{target}");
    }
}
