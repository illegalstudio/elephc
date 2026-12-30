//! Purpose:
//! Checks reads of an `ArrayAccess` object whose `offsetGet` returns `string`: the closure return
//! type derived from them, the release of their result, and the boxed-receiver dispatch table.
//!
//! Called from:
//! - The AST-to-EIR unit test harness.
//!
//! Key details:
//! - Every supported target is covered here; the executable fixtures in
//!   `tests/codegen/callables/closure_array_access_returns.rs` run only where CI executes programs.

use crate::ir::Op;
use crate::types::PhpType;

/// Lowers typed, nullable and `mixed` receivers and checks the shared read contract.
fn verify_typed_offset_get_reads(target: &str) {
    let source = r#"<?php
class Bag implements ArrayAccess {
    function offsetExists($o): bool { return true; }
    function offsetGet($o): string { return "g" . $o; }
    function offsetSet($o, $v): void {}
    function offsetUnset($o): void {}
}
function typed(Bag $a, string $k) { $f = fn() => $a[$k]; echo $f(); }
function nullable(?Bag $a, string $k) { $f = fn() => $a[$k]; echo $f(); }
function boxed(mixed $a, string $k) { $f = fn() => $a[$k]; echo $f(); }
typed(new Bag(), "k"); nullable(null, "k"); boxed(new Bag(), "k");
"#;
    let module = super::lower_source_at_for_target(
        source,
        std::path::Path::new("main.php"),
        std::path::Path::new("."),
        crate::codegen::platform::Target::parse(target).unwrap(),
    );
    let closure = |owner: &str| {
        module
            .closures
            .iter()
            .find(|function| function.name.contains(&format!("closure_{owner}_")))
            .unwrap_or_else(|| panic!("{target}: missing closure of {owner}"))
    };
    assert_eq!(closure("typed").return_php_type, PhpType::Str, "{target}: offsetGet return type");
    for owner in ["nullable", "boxed"] {
        assert_eq!(
            closure(owner).return_php_type.codegen_repr(),
            PhpType::Mixed,
            "{target}: {owner} receiver returns a boxed value"
        );
    }
    let read = closure("typed")
        .instructions
        .iter()
        .find(|inst| inst.op == Op::RuntimeCall)
        .expect("the typed read keeps its runtime call");
    assert!(!read.string_release_is_noop(), "{target}: the read result is an owned string");

    let asm = crate::codegen::generate_user_asm_from_ir(&module, false, false)
        .unwrap_or_else(|error| panic!("{target}: {error:?}"));
    let class_id = module.class_infos["Bag"].class_id;
    let wrapper = crate::names::interface_method_wrapper_symbol(
        class_id,
        module.interface_infos["ArrayAccess"].interface_id,
        "offsetget",
    );
    let table = asm.split_once("_class_offsetget_ptrs:\n").expect("offsetGet table").1;
    let entry = table
        .split(".globl")
        .next()
        .unwrap()
        .lines()
        .filter(|line| line.trim_start().starts_with(".quad "))
        .nth(class_id as usize)
        .expect("Bag row");
    assert!(entry.contains(&wrapper), "{target}: unboxed offsetGet entry: {entry}");
    assert!(asm.contains(&format!("{wrapper}:")), "{target}: missing boxing wrapper");
}

supported_target_cases!(typed_offset_get_reads, verify_typed_offset_get_reads);
