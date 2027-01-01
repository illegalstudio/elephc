//! Purpose:
//! Covers which scalar statics and aliased locals lowering stores boxed for a whole body, and
//! the assembly every supported target emits for them.
//!
//! Called from:
//! - `cargo test` through Rust's test harness.
//!
//! Key details:
//! - A missed local would truncate a stored value; a needless one only costs a box, so storage
//!   whose stores all keep the type must stay raw.
//! - The assembly test covers targets whose binaries the host cannot run.

use crate::ir::{Function, LocalKind};
use crate::types::PhpType;

/// Returns the storage types of the locals of `function` that are called `name`.
fn storage(function: &Function, name: &str) -> Vec<PhpType> {
    function
        .locals
        .iter()
        .filter(|local| matches!(local.kind, LocalKind::PhpLocal | LocalKind::StaticLocal))
        .filter(|local| local.name.as_deref() == Some(name))
        .map(|local| local.php_type.codegen_repr())
        .collect()
}

/// Lowers a function `f` with this body and returns the storage types of `$n`.
fn storage_of_n(body: &str) -> Vec<PhpType> {
    let module = super::lower_source(&format!("<?php function f() {{ {body} }} f();"));
    let function = module.functions.iter().find(|function| function.name == "f").unwrap();
    storage(function, "n")
}

/// A store of another type boxes the static or every name of the shared cell.
#[test]
fn stores_of_another_type_box_the_storage() {
    for body in [
        "static $n = 0; $n++;",
        "static $n = 0; $n = $n + 1;",
        "static $n = 0; $n = null;",
        "static $n = true; $n = 1.5;",
        "$n = 0; $x = &$n; $x = null;",
        "$n = 0; $x = &$n; $x = 1.5;",
        "$n = 0; $x = &$n; $x = $x + 1;",
        "$n = 0; $x = &$n; $y = &$x; $y = null;",
        "$n = 0; $x = &$n; foreach ([1.5] as $x) { echo $n; }",
    ] {
        let types = storage_of_n(body);
        assert!(!types.is_empty() && types.iter().all(|ty| *ty == PhpType::Mixed), "{body}: {types:?}");
    }
}

/// Storage whose stores all have its type keeps its raw representation.
#[test]
fn stores_of_the_same_type_keep_raw_storage() {
    for (body, expected) in [
        ("static $n = 0; echo $n;", PhpType::Int),
        ("static $n = 0; $n = 7;", PhpType::Int),
        ("static $n = 0.5; $n *= 2.0;", PhpType::Float),
        ("static $n = false; $n = true;", PhpType::Bool),
        ("$n = 0; $x = &$n; $x = 5;", PhpType::Int),
        ("$n = 'a'; $x = &$n; $x = 'b';", PhpType::Str),
    ] {
        assert_eq!(storage_of_n(body), [expected], "{body}");
    }
}

/// A body that stores a static counter in a static array gives the array boxed storage; one
/// that stores plain integers does not.
#[test]
fn static_arrays_that_store_a_changing_static_are_boxed() {
    for (body, boxed) in [
        ("static $c = 0; static $n = [1]; $c++; $n[] = $c;", true),
        ("static $c = 0; static $n = ['a' => 1]; $c++; $x = $c; $n['b'] = $x;", true),
        ("static $c = 0; static $n = [1]; $c++; $n[] = 5;", false),
        ("static $c = 0; static $n = [1]; $c++; $n[0] = (int)$c;", false),
    ] {
        assert_eq!(storage_of_n(body) == [PhpType::Mixed], boxed, "{body}");
    }
}

/// Every target lowers the three shapes: an overflowing static, a static passed to a method
/// whose by-reference declaration is pruned, and an aliased int that takes other types.
#[test]
fn boxed_scalar_storage_lowers_on_every_target() {
    let source = "<?php class C { function put(&$v) { $v++; } } \
        class D { function put($v) { echo $v; } } \
        function f() { static $n = PHP_INT_MAX; echo $n; $n++; } \
        function g($o) { static $n = 0; $o->put($n); $n = 'x'; } \
        function h() { $n = 0; $x = &$n; $x = null; $x = 1.5; $x = $x + 1; \
            foreach ([1.5] as $x) { echo $n; } return $n; } \
        f(); f(); g(new D); g(new D); echo h();";
    for target in ["macos-aarch64", "ios-arm64", "ios-sim-arm64", "linux-aarch64", "linux-x86_64"] {
        let module = super::lower_source_at_for_target(
            source,
            std::path::Path::new("main.php"),
            std::path::Path::new("."),
            crate::codegen::platform::Target::parse(target).unwrap(),
        );
        let f = module.functions.iter().find(|function| function.name == "f").unwrap();
        assert_eq!(storage(f, "n"), [PhpType::Mixed], "{target}");
        let h = module.functions.iter().find(|function| function.name == "h").unwrap();
        for name in ["n", "x"] {
            assert!(storage(h, name).iter().all(|ty| *ty == PhpType::Mixed), "{target}: ${name}");
        }
        crate::codegen::generate_user_asm_from_ir(&module, false, false)
            .unwrap_or_else(|error| panic!("{target}: {error:?}"));
    }
}
