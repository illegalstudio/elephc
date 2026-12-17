//! Purpose:
//! Covers native XML reference arguments and their independent cells on every target ABI.
//!
//! Called from:
//! - AST-to-EIR emitter CI.
//!
//! Key details:
//! - Writable selections materialize missing nodes, and never become property writeback plans.

/// Reference arguments select writable views before entering the ordinary managed-cell ABI.
fn verify_simplexml_reference_argument_write_selections(target: &str) {
    let source = r#"<?php
function replaceTargetXmlSelection(&$value): void { $value = 'replacement'; }
function passTargetXmlSelections(SimpleXMLElement $xml, string $name): void {
    replaceTargetXmlSelection($xml->missing);
    replaceTargetXmlSelection($xml->nested->child);
    replaceTargetXmlSelection($xml->{$name});
    replaceTargetXmlSelection($xml->p[0]);
    settype(var: $xml->q, type: 'integer');
}
function passErasedTargetXmlSelections(mixed $xml): void {
    if ($xml instanceof SimpleXMLElement) {
        replaceTargetXmlSelection($xml[0]);
    }
}
function passRuntimeTargetXmlSelections(mixed $callback, SimpleXMLElement $xml): void {
    $callback($xml->runtime);
    $callback(value: $xml->runtimeNamed[0]);
}
$xml = new SimpleXMLElement('<r><p>old</p><q>4</q></r>');
passTargetXmlSelections($xml, 'p');
passErasedTargetXmlSelections($xml);
passRuntimeTargetXmlSelections(replaceTargetXmlSelection(...), $xml);
"#;
    let module = super::lower_source_at_for_target(source, std::path::Path::new("main.php"),
        std::path::Path::new("."), crate::codegen::platform::Target::parse(target).unwrap());
    let function = module.functions.iter().find(|function| function.name == "passTargetXmlSelections").unwrap();
    assert!(function.instructions.iter().any(|inst| inst.op == crate::ir::Op::MethodCall
        && matches!(inst.immediate, Some(crate::ir::Immediate::Data(id))
            if module.data.strings[id.as_raw() as usize] == "__elephc_property_reference_fetch")),
        "{target}: reference binding must select in write context");
    assert!(!function.instructions.iter().any(|inst| inst.op == crate::ir::Op::PropSet),
        "{target}: replacing an independent reference must not write the XML property back");
    let erased = module.functions.iter().find(|function| function.name == "passErasedTargetXmlSelections").unwrap();
    assert!(erased.instructions.iter().any(|inst| inst.op == crate::ir::Op::MethodCall
        && matches!(inst.immediate, Some(crate::ir::Immediate::Data(id))
            if module.data.strings[id.as_raw() as usize] == "__elephc_dimension_select")),
        "{target}: checked XML dimensions must retain write context in boxed storage");
    let runtime = module.functions.iter().find(|function| function.name == "passRuntimeTargetXmlSelections").unwrap();
    assert!(module.required_runtime_features.eval_bridge,
        "{target}: runtime passing-mode metadata requires the bridge even without source eval");
    assert!(runtime.instructions.iter().any(|inst| inst.op == crate::ir::Op::RuntimeCall
        && inst.immediate == Some(crate::ir::Immediate::RuntimeCall(crate::ir::RuntimeCallTarget::CallableParameterIsByRef))),
        "{target}: resolve passing modes before choosing the XML read context");
    let assembly = crate::codegen::generate_user_asm_from_ir(&module, false, false).unwrap();
    assert!(assembly.contains("__elephc_eval_callable_parameter_is_by_ref"), "{target}: emit the passing-mode bridge");
}

supported_target_cases!(simplexml_reference_argument_write_selections, verify_simplexml_reference_argument_write_selections);

/// A build without the interpreter answers the passing-mode query natively: no eval context is declared, so no
/// function carries an `EvalContext` local and the interpreter bridge is not requested.
fn verify_no_interpreter_passing_mode_query_declares_no_eval_context(target: &str) {
    let source = r#"<?php
function mkXml() { return new SimpleXMLElement('<r><q>1</q></r>'); }
function viaCallable(callable $callback, array $items, object $holder): void {
    $callback($items['k']);
    $callback($holder->p);
    $callback(string: $items['n']);
}
function viaClosureVariable(): void {
    $f = function (&$value) { $value .= 'x'; };
    $items = ['k' => 'a'];
    $f($items['k']);
}
function viaMixed(mixed $callback, mixed $xml): void { $callback($xml->q); }
function sorted(array $rows, callable $by): array {
    usort($rows, fn($a, $b) => $by($a['n'], $b['n']));
    uasort($rows, fn($a, $b) => $a['n'] <=> $b['n']);
    return $rows;
}
sorted([['n' => 2], ['n' => 1]], fn($x, $y) => $x <=> $y);
viaCallable('strtoupper', ['k' => 'a', 'n' => 'b'], (object) ['p' => 'c']);
viaClosureVariable();
viaMixed(fn($v) => $v, mkXml());
"#;
    crate::no_interpreter::set_enabled(true);
    let module = super::lower_source_at_for_target(source, std::path::Path::new("main.php"),
        std::path::Path::new("."), crate::codegen::platform::Target::parse(target).unwrap());
    crate::no_interpreter::set_enabled(false);
    for function in &module.functions {
        assert!(!function.locals.iter().any(|local| matches!(local.kind, crate::ir::LocalKind::EvalContext)),
            "{target}: {} must declare no eval context in a build without the interpreter", function.name);
    }
    let query = module.functions.iter().find(|function| function.name == "viaMixed").unwrap();
    assert!(query.instructions.iter().any(|inst| inst.op == crate::ir::Op::RuntimeCall
        && inst.immediate == Some(crate::ir::Immediate::RuntimeCall(crate::ir::RuntimeCallTarget::CallableParameterIsByRef))),
        "{target}: the passing-mode query is still emitted");
    assert!(!module.required_runtime_features.eval_bridge, "{target}: no interpreter requested");
}

supported_target_cases!(no_interpreter_passing_mode_query_declares_no_eval_context, verify_no_interpreter_passing_mode_query_declares_no_eval_context);

/// Lowers the Symfony Demo's passing-mode query shapes (plus the compiler's own `usort`/`uasort`
/// comparator helpers) in a build without the interpreter: no function declares an eval context and the
/// interpreter bridge is not requested for `target`.
fn verify_no_interpreter_demo_shapes_request_no_interpreter(target: &str) {
    let source = include_str!("../../../tests/fixtures/no_interpreter_by_ref_demo_shapes.php");
    crate::no_interpreter::set_enabled(true);
    let module = super::lower_source_at_for_target(source, std::path::Path::new("main.php"),
        std::path::Path::new("."), crate::codegen::platform::Target::parse(target).unwrap());
    crate::no_interpreter::set_enabled(false);
    for function in &module.functions {
        assert!(!function.locals.iter().any(|local| matches!(local.kind, crate::ir::LocalKind::EvalContext)),
            "{target}: {} must declare no eval context in a build without the interpreter", function.name);
    }
    assert!(!module.required_runtime_features.eval_bridge, "{target}: no interpreter requested");
}

supported_target_cases!(no_interpreter_demo_shapes_request_no_interpreter, verify_no_interpreter_demo_shapes_request_no_interpreter);

/// The number of passing-mode queries `function` carries.
fn query_count(function: &crate::ir::Function) -> usize {
    function.instructions.iter().filter(|inst| inst.op == crate::ir::Op::RuntimeCall
        && inst.immediate == Some(crate::ir::Immediate::RuntimeCall(crate::ir::RuntimeCallTarget::CallableParameterIsByRef))).count()
}

/// A callable resolved only at run time asks its passing mode once per place argument (element,
/// property, static property) and never for anything else: plain values and variables, a
/// statically known callee, array builtins, `call_user_func` (always by value) and the
/// compiler's own helpers carry no query.
fn verify_passing_mode_queries_are_counted_per_place_argument(target: &str) {
    let source = r#"<?php
class Box { public $p = 1; public static $s = 2; public $items = [1]; }
function known(&$v) { $v = 1; }
function placeArguments(callable $cb, array $a, Box $o) {
    $cb($a['k']);
    $cb($o->p);
    $cb(Box::$s);
    $cb($o->items[0], $a[1]);
}
function noPlaceArguments(callable $cb, array $a, Box $o) {
    $x = 1;
    $cb($x);
    $cb(1 + 2, 'lit', $a);
    $cb(...$a);
    call_user_func($cb, $a['k'], $o->p);
    usort($a, fn ($l, $r) => $l <=> $r);
    array_map($cb, $a);
}
function propertyOnly(callable $cb, Box $o) { $cb($o->p); }
function staticOnly(callable $cb) { $cb(Box::$s); }
function elementOnly(callable $cb, array $a) { $cb($a['k']); }
function plainOnly(callable $cb) { $x = 1; $cb($x); }
function knownCallee(array $a, Box $o) {
    known($a[0]);
    known($o->p);
    $f = 'known';
}
placeArguments(fn ($v) => $v, ['k' => 1, 1 => 2], new Box);
noPlaceArguments(fn ($v) => $v, [3, 1], new Box);
knownCallee([1], new Box);
propertyOnly(fn ($v) => $v, new Box);
staticOnly(fn ($v) => $v);
elementOnly(fn ($v) => $v, ['k' => 1]);
plainOnly(fn ($v) => $v);
"#;
    let module = super::lower_source_at_for_target(source, std::path::Path::new("main.php"),
        std::path::Path::new("."), crate::codegen::platform::Target::parse(target).unwrap());
    let count = |name: &str| module.functions.iter().find(|function| function.name == name).map(query_count);
    assert_eq!(count("placeArguments"), Some(5), "{target}: one query per place argument");
    assert_eq!(count("noPlaceArguments"), Some(0), "{target}: no place argument, no query");
    assert_eq!(count("knownCallee"), Some(0), "{target}: a statically known callee needs no query");
    for function in module.functions.iter().filter(|function| function.name.starts_with("__elephc_")) {
        assert_eq!(query_count(function), 0, "{target}: compiler helper {} needs no query", function.name);
    }
    // The exceptional write-back edge is one handler per site that owes a write-back (a property,
    // a static property here; an element bound as a real reference and a
    // site without a place owe none, and the cleanup itself is shared code, not a ladder.
    let handlers = |name: &str| module.functions.iter().find(|function| function.name == name)
        .map(|function| function.instructions.iter().filter(|inst| inst.op == crate::ir::Op::TryPushHandler).count());
    assert_eq!(handlers("propertyOnly"), Some(1), "{target}: a property owes a write-back: one unwind handler");
    assert_eq!(handlers("staticOnly"), Some(1), "{target}: a static property owes a write-back: one unwind handler");
    assert_eq!(handlers("elementOnly"), Some(0), "{target}: an element binds as a real reference: no handler");
    assert_eq!(handlers("plainOnly"), Some(0), "{target}: no place, no handler");
    assert_eq!(handlers("knownCallee"), Some(0), "{target}: a known callee needs no handler");
}

supported_target_cases!(passing_mode_queries_are_counted_per_place_argument, verify_passing_mode_queries_are_counted_per_place_argument);

/// The selection cell of a place argument (a reference cell, its boxed null and its owner record)
/// is built only on the by-reference edge: every cell promotion of a call site sits in a block
/// entered through the captured passing mode, so a by-value callee (the common case) pays for none
/// of them per call, and the retirement is gated the same way.
fn verify_selection_cell_is_built_only_on_the_by_reference_edge(target: &str) {
    let source = r#"<?php
function loop3(callable $f, array $a, int $n) {
    for ($i = 0; $i < $n; $i++) { $f($a[$i]); }
}
function twoPlaces(callable $f, array $a) { $f($a[0], $a[1]); }
function noPlace(callable $f, int $x) { $f($x); }
loop3(fn ($v) => $v, [1, 2], 2);
twoPlaces(fn ($v, $w) => $v, [1, 2]);
noPlace(fn ($v) => $v, 1);
"#;
    let module = super::lower_source_at_for_target(source, std::path::Path::new("main.php"),
        std::path::Path::new("."), crate::codegen::platform::Target::parse(target).unwrap());
    let blocks_named = |function: &crate::ir::Function, prefix: &str| function.blocks.iter()
        .filter(|block| block.name.starts_with(prefix)).count();
    for (name, sites) in [("loop3", 1), ("twoPlaces", 2), ("noPlace", 0)] {
        let function = module.functions.iter().find(|function| function.name == name).unwrap();
        let promotions: Vec<_> = function.blocks.iter().flat_map(|block| block.instructions.iter()
            .map(move |id| (block, id)))
            .filter(|(_, id)| function.instructions[id.as_raw() as usize].op == crate::ir::Op::PromoteLocalRefCell)
            .collect();
        assert!(promotions.iter().all(|(block, _)| block.name.starts_with("selection.cell")),
            "{target}: {name}: a cell promotion outside the by-reference edge");
        assert_eq!(blocks_named(function, "selection.cell"), sites, "{target}: {name}: one cell block per place argument");
        assert_eq!(function.blocks.iter().filter(|block| block.name == "selection.retire").count(), sites, "{target}: {name}: one retirement block per place argument");
        assert!(promotions.len() <= sites, "{target}: {name}: at most one promotion per place argument");
    }
}

supported_target_cases!(selection_cell_is_built_only_on_the_by_reference_edge, verify_selection_cell_is_built_only_on_the_by_reference_edge);
