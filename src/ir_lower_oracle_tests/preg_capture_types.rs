//! Purpose:
//! Checks the typed frame storage of first-use regex capture outputs on every target.
//!
//! Called from:
//! - The AST-to-EIR regression test module.
//!
//! Key details:
//! - A first-use output is a raw frame slot of the capture type, initialized with an empty array,
//!   instead of a boxed `Mixed` reference cell.
//! - `preg_match_all()` without `$flags` or `$offset` keeps three operands and rebuilds its boxed
//!   runtime matrix as `array<array<string>>`; a call with `$flags` stores `array<mixed>`.

use crate::ir::Op;
use crate::types::PhpType;

/// Returns the PHP storage type of the local named `name` in `function`.
fn local_type(function: &crate::ir::Function, name: &str) -> PhpType {
    function.locals.iter()
        .find(|local| local.name.as_deref() == Some(name))
        .unwrap_or_else(|| panic!("{} has no local ${}", function.name, name))
        .php_type.clone()
}

/// Checks first-use capture storage and the typed matrix conversion for one supported target.
fn verify(target: &str) {
    let target = crate::codegen_support::platform::Target::parse(target).unwrap();
    let module = super::lower_source_at_for_target(r#"<?php
function rows(string $s): array { preg_match_all('/(\w)\w*/', $s, $m); return array_unique($m[1]); }
function row(string $s): int { preg_match('/(\w)(\w)/', $s, $m); return count(array_unique($m)); }
function cells(string $s): int { preg_match_all('/(\w)/', $s, $m, PREG_SET_ORDER); return count($m); }
echo count(rows('ab cd')), row('ab'), cells('ab');
"#, std::path::Path::new("main.php"), std::path::Path::new("."), target);
    let strings = PhpType::Array(Box::new(PhpType::Str));
    for (name, expected, operands) in [
        ("rows", PhpType::Array(Box::new(strings.clone())), 3),
        ("row", strings.clone(), 3),
        ("cells", PhpType::Array(Box::new(PhpType::Mixed)), 4),
    ] {
        let function = module.functions.iter().find(|function| function.name == name).unwrap();
        assert_eq!(local_type(function, "m"), expected, "{name}: output storage");
        assert!(
            function.instructions.iter().all(|inst| !matches!(
                inst.op, Op::PromoteLocalRefCell | Op::LoadRefCell | Op::LoadRefCellValue
            )),
            "{name}: a first-use output needs no reference cell",
        );
        let empty = function.instructions.iter().any(|inst| {
            inst.op == Op::ArrayNew
                && inst.result.and_then(|value| function.value(value))
                    .is_some_and(|value| value.php_type == expected)
        });
        assert!(empty, "{name}: the output starts as an empty array of the capture type");
        let call = function.instructions.iter()
            .find(|inst| inst.op == Op::RuntimeCall && inst.operands.len() >= 3)
            .unwrap_or_else(|| panic!("{name}: no capturing regex call"));
        assert_eq!(call.operands.len(), operands, "{name}: regex call operands");
    }
    let assembly = crate::codegen::generate_user_asm_from_ir(&module, false, false).unwrap();
    assert!(assembly.contains("__rt_preg_match_all_capture"));
    assert!(assembly.contains("__rt_array_unbox_slots"),
        "the boxed capture matrix is rebuilt as typed rows");
}

/// Keeps every target independently scheduled under the CI timeout.
macro_rules! target_test {
    ($name:ident, $target:literal) => {
        /// Checks typed first-use capture storage for this target.
        #[test]
        fn $name() { verify($target); }
    };
}

target_test!(preg_capture_types_macos, "macos-aarch64");
target_test!(preg_capture_types_ios, "ios-arm64");
target_test!(preg_capture_types_ios_sim, "ios-sim-arm64");
target_test!(preg_capture_types_linux_arm, "linux-aarch64");
target_test!(preg_capture_types_linux_x86, "linux-x86_64");
