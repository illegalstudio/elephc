//! Purpose:
//! Regression tests for the reachability heuristic that plans the synthetic `clone()` override
//! applicators: a method NAMED `clone` must not look like a callable, while the elephc callable
//! extension must still plan one.
//!
//! Called from:
//! - `cargo test` through the AST-to-EIR regression module.
//!
//! Key details:
//! - The applicators are named through `internal_generated_function_name("clone_apply", ...)`,
//!   so the lowered function table carries the substring `clone_apply`.

use std::path::Path;

/// Lowers one fixture for macOS ARM64 and returns every lowered function name.
fn lowered_function_names(source: &str) -> Vec<String> {
    let target = crate::codegen_support::platform::Target::parse("macos-aarch64").unwrap();
    let module = super::lower_source_at_for_target(
        source,
        Path::new("main.php"),
        Path::new("."),
        target,
    );
    module
        .functions
        .iter()
        .map(|function| function.name.clone())
        .collect()
}

/// Lowers and fully emits one fixture for macOS ARM64, returning the user assembly.
fn lowered_assembly(source: &str) -> String {
    let target = crate::codegen_support::platform::Target::parse("macos-aarch64").unwrap();
    let module = super::lower_source_at_for_target(
        source,
        Path::new("main.php"),
        Path::new("."),
        target,
    );
    crate::codegen::generate_user_asm_from_ir(&module, false, false).expect("user assembly")
}

/// A class method named `clone` is a member name: calling it must not plan the override
/// applicators for every class (Symfony's `DeepCloner::clone()` did, at 76% of the web code).
#[test]
fn a_method_named_clone_does_not_plan_clone_applicators() {
    let names = lowered_function_names(
        r#"<?php
class DeepCloner {
    public function clone(): int { return 7; }
}
function call_clone(DeepCloner $cloner): int { return $cloner->clone(); }
echo call_clone(new DeepCloner());
"#,
    );
    assert!(
        !names.iter().any(|name| name.contains("clone_apply")),
        "a method named clone planned applicators: {names:?}"
    );
}

/// The elephc callable extension (`$f = 'clone'; $f($obj, [...])`) still reaches the override
/// applicators.
#[test]
fn a_callable_clone_still_plans_applicators() {
    let names = lowered_function_names(
        r#"<?php
class C { public int $x = 1; }
$o = new C();
$f = 'clone';
$copy = $f($o, ['x' => 2]);
echo $copy->x;
"#,
    );
    assert!(
        names.iter().any(|name| name.contains("clone_apply")),
        "the callable clone lost its applicator: {names:?}"
    );
}

/// The same fixture at the assembly level: no applicator body reaches the emitted text, and the
/// listing stays small. This is the build-volume guard for the regression that cost 76% of the
/// web code.
#[test]
fn a_method_named_clone_emits_no_applicator_bodies() {
    let asm = lowered_assembly(
        r#"<?php
class DeepCloner {
    public function clone(): int { return 7; }
}
function call_clone(DeepCloner $cloner): int { return $cloner->clone(); }
echo call_clone(new DeepCloner());
"#,
    );
    assert!(
        !asm.contains("clone_u_apply"),
        "the assembly carries an applicator body"
    );
    assert!(
        asm.len() < 2_000_000,
        "the assembly exploded to {} bytes",
        asm.len()
    );
}
