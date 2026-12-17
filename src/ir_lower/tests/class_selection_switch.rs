//! Purpose:
//! Pins that run-time class selection costs a constant number of blocks per call site.
//!
//! Called from:
//! - The all-target AST-to-EIR call regression suite.
//!
//! Key details:
//! - An opaque-receiver method call and a boxed hooked-property read used to test the receiver's class
//!   against every candidate class in turn: three blocks and a string comparison per `__call` or
//!   `__get` class, 36% of the Symfony Demo's instructions. A program that loads no code at run
//!   time knows every class id, so one switch on the id selects the arm.
//! - The tests compare programs with 1 and 40 candidate classes: the block count of the lowered
//!   function must not depend on that number, while the switch carries one case per class.

use crate::ir::{Op, Terminator};

/// Builds a program with `classes` classes declaring `magic` and a function using `usage`.
fn program(classes: usize, magic: &str, usage: &str) -> String {
    let mut source = String::from("<?php\n");
    for index in 0..classes {
        source.push_str(&format!("class Magic{index} {{ {magic} }}\n"));
    }
    source.push_str(&format!("function probe(mixed $object): mixed {{ return {usage}; }}\n"));
    source.push_str("probe(new Magic0());\n");
    source
}

/// Lowers `source` for `target` and returns the named function's block count and switch case counts.
fn shape(source: &str, target: &str) -> (usize, Vec<usize>) {
    let module = super::lower_source_at_for_target(source, std::path::Path::new("main.php"),
        std::path::Path::new("."), crate::codegen::platform::Target::parse(target).unwrap());
    let function = module.functions.iter().find(|function| function.name == "probe").unwrap();
    let cases = function.blocks.iter().filter_map(|block| match &block.terminator {
        Some(Terminator::Switch { cases, .. }) => Some(cases.len()),
        _ => None,
    }).collect();
    (function.blocks.len(), cases)
}

/// A method call through an opaque receiver selects its `__call` arm with one switch.
fn verify_method_call_selection(target: &str) {
    let magic = "public function __call($name, $arguments) { return 1; }";
    let (few_blocks, few_cases) = shape(&program(1, magic, "$object->frobnicate(1)"), target);
    let (many_blocks, many_cases) = shape(&program(40, magic, "$object->frobnicate(1)"), target);
    assert_eq!(few_blocks, many_blocks, "{target}: blocks per call site must not grow with the class count");
    // Each switch in the call site lists every class once: the case count scales with the classes
    // while the number of switches (and blocks) stays put.
    assert_eq!(few_cases.len(), many_cases.len(), "{target}: the number of switches is constant");
    // The prelude's own `__call` classes add a fixed number of cases to every switch.
    assert!(few_cases.iter().zip(&many_cases).all(|(few, many)| *many == few + 39),
        "{target}: one case per added class in each switch: {few_cases:?} vs {many_cases:?}");
}

/// A boxed property read selects its property `get` hook with one switch.
fn verify_property_hook_selection(target: &str) {
    let hooked = "public int $frobnicate { get => 1; }";
    let (few_blocks, few_cases) = shape(&program(1, hooked, "$object->frobnicate"), target);
    let (many_blocks, many_cases) = shape(&program(40, hooked, "$object->frobnicate"), target);
    assert_eq!(few_blocks, many_blocks, "{target}: blocks per property read must not grow with the class count");
    assert_eq!(few_cases.len(), many_cases.len(), "{target}: the number of switches is constant");
    assert!(few_cases.iter().all(|cases| *cases == 1), "{target}: the hook class is one switch case: {few_cases:?}");
    assert!(many_cases.iter().all(|cases| *cases == 40), "{target}: every hook class is a switch case: {many_cases:?}");
}

/// An indexed write through an opaque receiver tells the classes that own a dynamic property hash
/// apart with one switch: the number of compares must not depend on the class count.
fn verify_indexed_write_selection(target: &str) {
    let write = |classes: usize| {
        let mut source = String::from("<?php\n");
        for index in 0..classes {
            source.push_str(&format!("#[AllowDynamicProperties] class Bag{index} {{ }}\n"));
        }
        source.push_str("function probe(mixed $object): mixed { $object->bag['k'] += 5; return 1; }\n");
        source.push_str("probe(new Bag0());\n");
        let module = super::lower_source_at_for_target(&source, std::path::Path::new("main.php"),
            std::path::Path::new("."), crate::codegen::platform::Target::parse(target).unwrap());
        // An opaque receiver's write runs in a shared helper, so every function is searched for the
        // switch that carries a case per `#[AllowDynamicProperties]` class.
        let helpers = module.functions.iter().filter(|function| function.blocks.iter().any(|block|
            matches!(&block.terminator, Some(Terminator::Switch { cases, .. }) if cases.len() >= classes)));
        let mut compares = 0;
        let mut cases: Vec<usize> = Vec::new();
        for function in helpers {
            compares += function.instructions.iter().filter(|inst| inst.op == Op::ICmp).count();
            cases.extend(function.blocks.iter().filter_map(|block| match &block.terminator {
                Some(Terminator::Switch { cases, .. }) => Some(cases.len()),
                _ => None,
            }));
        }
        (compares, cases)
    };
    let (few_compares, few_cases) = write(2);
    let (many_compares, many_cases) = write(40);
    assert_eq!(few_compares, many_compares, "{target}: compares per write must not grow with the class count");
    assert!(!few_cases.is_empty() && few_cases.len() == many_cases.len(), "{target}: the number of switches is constant");
    assert!(many_cases.iter().any(|cases| *cases >= 40), "{target}: one case per class: {many_cases:?}");
}

/// Both selections read the receiver's class id rather than comparing its name.
fn verify_selection_reads_the_class_id(target: &str) {
    let source = program(3, "public function __call($name, $arguments) { return 1; }", "$object->frobnicate(1)");
    let module = super::lower_source_at_for_target(&source, std::path::Path::new("main.php"),
        std::path::Path::new("."), crate::codegen::platform::Target::parse(target).unwrap());
    let function = module.functions.iter().find(|function| function.name == "probe").unwrap();
    assert!(function.instructions.iter().any(|inst| inst.op == Op::ObjectClassId),
        "{target}: the class is selected by id");
    assert!(!function.instructions.iter().any(|inst| inst.op == Op::StrictEq),
        "{target}: no class-name comparison remains");
}

supported_target_cases!(method_call_class_selection, verify_method_call_selection);
supported_target_cases!(property_hook_class_selection, verify_property_hook_selection);
supported_target_cases!(selection_reads_the_class_id, verify_selection_reads_the_class_id);
supported_target_cases!(indexed_write_class_selection, verify_indexed_write_selection);
