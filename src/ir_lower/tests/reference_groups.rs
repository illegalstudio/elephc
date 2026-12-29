//! Purpose:
//! Covers which locals lowering boxes because a shared reference can change their storage type,
//! and the assembly every supported target emits for them.
//!
//! Called from:
//! - `cargo test` through Rust's test harness.
//!
//! Key details:
//! - A missed local would be read in a stale representation, so each kind of write is listed.
//! - References whose writes keep one type must stay typed: they would only get slower.
//! - The target loop covers targets whose binaries the host cannot run.

use crate::types::PhpType;

const TARGETS: [&str; 5] =
    ["macos-aarch64", "ios-arm64", "ios-sim-arm64", "linux-aarch64", "linux-x86_64"];

/// Lowers `source` for `target`.
fn lower_for(source: &str, target: &str) -> crate::ir::Module {
    super::lower_source_at_for_target(
        source,
        std::path::Path::new("main.php"),
        std::path::Path::new("."),
        crate::codegen::platform::Target::parse(target).unwrap(),
    )
}

/// Returns whether the PHP local `$a` of function `f` has boxed storage.
fn boxes_a(module: &crate::ir::Module) -> bool {
    let function = module.functions.iter().find(|function| function.name == "f").expect("missing f");
    let local = function
        .locals
        .iter()
        .find(|local| local.name.as_deref() == Some("a"))
        .expect("missing $a");
    local.php_type.codegen_repr() == PhpType::Mixed
}

/// Every write that can change the type of the shared value boxes the variable on every target.
#[test]
fn type_changing_reference_writes_box_the_variable() {
    for body in [
        "$a = [1]; $r = &$a; $r[] = 's';",
        "$a = [1]; $r = &$a; $a['k'] = 1;",
        "$a = null; $r = &$a; if ($v) { $r = $v; }",
        "$a = 1; $r = &$a; $s = &$r; $s = 'x';",
        "$a = null; $g = function () use (&$a) { $a = 'x'; }; $g();",
        "$a = null; $l = [&$a]; $l[0] = 'x';",
        "$a = 1; $l = [&$a]; $copy = $l; $copy[0] = 'x';",
        "$a = 1; $x = 's'; $r = &$a; if ($v) { $r = &$x; } echo $r;",
        "$a = 1; $x = 's'; $r = &$a; $r = &$x; $r = 't';",
        "$a = ['k' => 1]; $r = &$a; $r['j'] = 's';",
        "$a = ['k' => 1]; $r = &$a; $r['7'] = 2;",
    ] {
        let source = format!("<?php function f($v) {{ {body} return $a; }} var_dump(f('z'));");
        for target in TARGETS {
            let module = lower_for(&source, target);
            assert!(boxes_a(&module), "{target}: {body}");
            crate::codegen::generate_user_asm_from_ir(&module, false, false)
                .unwrap_or_else(|error| panic!("{target}: {body}: {error:?}"));
        }
    }
}

/// References whose writes keep one storage type keep the typed variable.
#[test]
fn type_preserving_references_stay_typed() {
    for body in [
        "$a = 'x'; $r = &$a; $r = 'y'; $r .= 'z';",
        "$a = [1]; $r = &$a; $r[] = 2;",
        "$a = 1.5; $r = &$a; $r = 2.5;",
        "$a = [1]; $r = &$a; array_push($r, 2); array_pop($a);",
        "$a = [[1]]; $r = &$a; array_push($r[0], 2); sort($a[0]);",
        "$a = ['k' => 1]; $r = &$a; $r['j'] = 2; $a = ['z' => 3];",
        "$a = 'x'; $y = 'y'; $r = &$a; $r = &$y; $r = 'z';",
        "$a = 1.5; $t = 's'; unset($t); $t = 2.5; $r = &$a; $r = $t;",
    ] {
        let source = format!("<?php function f($v) {{ {body} return $a; }} var_dump(f('z'));");
        assert!(!boxes_a(&super::lower_source(&source)), "{body}");
    }
}
