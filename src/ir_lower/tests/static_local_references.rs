//! Purpose:
//! Covers which `static` locals lowering stores in a managed reference cell, and the assembly
//! every supported target emits for one.
//!
//! Called from:
//! - `cargo test` through Rust's test harness.
//!
//! Key details:
//! - Only a static its body can use as a reference pays for the cell. A missed one would lose
//!   writes, so each kind of reference use is listed; plain statics must stay inline.
//! - The assembly test checks the shared contract (create once, release at exit) on targets
//!   whose binaries the host cannot run.

use crate::ir::{LocalKind, Op};
use crate::types::PhpType;

/// Returns the names of the statics of `f` in `source` that own a reference cell.
fn cell_statics(source: &str) -> Vec<String> {
    let module = super::lower_source(source);
    let function = module
        .functions
        .iter()
        .find(|function| function.name == "f")
        .expect("missing function f");
    let mut names: Vec<_> = function
        .locals
        .iter()
        .filter(|local| local.kind == LocalKind::StaticLocalCell)
        .filter_map(|local| local.name.as_deref()?.strip_suffix("#static").map(str::to_string))
        .collect();
    names.sort();
    names.dedup();
    names
}

/// Every way a body can use a static as a reference selects cell storage for that static only.
#[test]
fn reference_uses_select_cell_storage() {
    for usage in [
        "$r = &$a;",
        "$other = 1; $a = &$other;",
        "unset($a);",
        "if ($argc) { while ($argc-- > 3) { unset($a); } }",
        "$g = function () use (&$a) { return 1; };",
        "$list = [&$a];",
        "set($a);",
        "set(x: $a);",
        "settype($a, 'string');",
        "foreach ([1] as $k => $v) { set($a); }",
    ] {
        let source = format!(
            "<?php function set(mixed &$x) {{ $x = 1; }} \
             function f(int $argc) {{ static $a = null; static $b = 1; $b++; {usage} return $b; }} \
             echo f(1);"
        );
        assert_eq!(cell_statics(&source), ["a"], "{usage}");
    }
}

/// Statics that are only read, assigned or passed by value stay inline.
#[test]
fn plain_statics_stay_inline() {
    for usage in [
        "$a++;",
        "$a = strlen('x') + $a;",
        "take($a);",
        "$g = function () use ($a) { return $a; };",
        "echo isset($a), empty($a);",
        "foreach ([1, 2] as $v) { $a += $v; }",
    ] {
        let source = format!(
            "<?php function take($x) {{ return $x; }} \
             function f() {{ static $a = 1; {usage} return $a; }} echo f();"
        );
        assert!(cell_statics(&source).is_empty(), "{usage}");
    }
}

/// Every target creates the cell in the guarded initializer, binds it on each call and releases
/// the symbol's share when the program ends.
#[test]
fn static_cells_are_created_bound_and_released_on_every_target() {
    assert_cell_on_every_target(
        "<?php function f() { static $n = 0; $r = &$n; $r++; return $n; } echo f(), f();",
        PhpType::Mixed,
    );
}

/// A static passed to a typed scalar parameter owns a cell with that raw payload on every target.
#[test]
fn typed_static_cells_are_created_bound_and_released_on_every_target() {
    for (ty, init, write, payload) in [
        ("int", "0", "$x += 2;", PhpType::Int),
        ("float", "1.5", "$x *= 2;", PhpType::Float),
        ("string", "'a'", "$x .= 'b';", PhpType::Str),
        ("bool", "false", "$x = !$x;", PhpType::Bool),
    ] {
        assert_cell_on_every_target(
            &format!(
                "<?php function set({ty} &$x) {{ {write} }} \
                 function f() {{ static $n = {init}; set($n); return $n; }} echo f(), f();"
            ),
            payload,
        );
    }
}

/// Checks the cell protocol and payload of the one static in `f`, and its assembly per target.
fn assert_cell_on_every_target(source: &str, payload: PhpType) {
    for target in ["macos-aarch64", "ios-arm64", "ios-sim-arm64", "linux-aarch64", "linux-x86_64"] {
        let module = super::lower_source_at_for_target(
            source,
            std::path::Path::new("main.php"),
            std::path::Path::new("."),
            crate::codegen::platform::Target::parse(target).unwrap(),
        );
        let function = module.functions.iter().find(|function| function.name == "f").unwrap();
        let count = |op| function.instructions.iter().filter(|inst| inst.op == op).count();
        let cell = function.locals.iter().find(|local| local.kind == LocalKind::StaticLocalCell);
        assert_eq!(cell.map(|local| &local.php_type), Some(&payload), "{target}: {source}");
        assert_eq!(count(Op::InitStaticLocal), 1, "{target}");
        assert_eq!(count(Op::LoadStaticLocalRefCell), 1, "{target}");
        assert_eq!(count(Op::LoadStaticLocal) + count(Op::StoreStaticLocal), 0, "{target}");

        let asm = crate::codegen::generate_user_asm_from_ir(&module, false, false)
            .unwrap_or_else(|error| panic!("{target}: {error:?}"));
        assert!(asm.contains("__rt_reference_cell_new"), "{target}: no cell is created");
        let release = asm.rfind("__rt_reference_cell_release").unwrap_or_else(|| {
            panic!("{target}: the static's cell is never released")
        });
        let cleanup = asm.find("static_local_cleanup_done").unwrap_or_else(|| {
            panic!("{target}: the program ends without a static cleanup")
        });
        assert!(release > cleanup, "{target}: the static's cell is not released at exit");
    }
}
