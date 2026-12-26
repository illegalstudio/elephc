//! Purpose:
//! EIR shape coverage for the runtime check on a `mixed` argument bound to a declared scalar.
//!
//! Called from:
//! - `cargo test` through Rust's test harness.
//!
//! Key details:
//! - The guard is one `ScalarParamGuard` instruction on the boxed argument, adding no basic
//!   block; statically typed arguments and nullable parameters must not pay for it.
//! - A builtin's plain scalar parameter is checked the same way, by PHP's internal-function rules.

use crate::ir::Op;

/// Counts scalar-parameter guards emitted in one lowered function.
fn scalar_predicates(module: &crate::ir::Module, name: &str) -> usize {
    let function = module
        .functions
        .iter()
        .find(|function| function.name == name)
        .unwrap_or_else(|| panic!("missing function {name}"));
    function
        .instructions
        .iter()
        .filter(|inst| inst.op == Op::ScalarParamGuard)
        .count()
}

/// Verifies only the `mixed` argument bound to a non-nullable scalar parameter is checked:
/// typed arguments, a `?string` parameter and a `= null` default emit no predicate, while a
/// builtin's `string` parameter is checked like a user function's.
#[test]
fn mixed_argument_to_scalar_parameter_is_guarded_only_where_needed() {
    let module = super::lower_source(
        r#"<?php
function take(string $s): string { return $s; }
function takeNullable(?string $s): string { return (string) $s; }
function takeDefault(string $s = null): string { return (string) $s; }
function fromMixed(mixed $v): string { return take($v); }
function fromString(string $v, int $i): string { return take($v) . take($i) . take("x"); }
function intoNullable(mixed $v): string { return takeNullable($v) . takeDefault($v); }
function intoBuiltin(mixed $v): int { return strlen($v); }
echo fromMixed("a"), fromString("b", 1), intoNullable(null), intoBuiltin("c");
"#,
    );
    assert_eq!(scalar_predicates(&module, "fromMixed"), 1);
    let from_mixed = module.functions.iter().find(|function| function.name == "fromMixed").unwrap();
    assert_eq!(from_mixed.blocks.len(), 1, "the guard must not split the caller's block");
    assert_eq!(scalar_predicates(&module, "fromString"), 0);
    assert_eq!(scalar_predicates(&module, "intoNullable"), 0);
    assert_eq!(scalar_predicates(&module, "intoBuiltin"), 1);
}

/// Verifies every supported target lowers the guard with its rejection in the cold section:
/// the hot path names the cold label, and the type-error construction follows it.
#[test]
fn scalar_param_guard_emits_out_of_line_rejection_on_every_target() {
    let source = r#"<?php
class Name { public function __toString(): string { return "n"; } }
function take(string $s): string { return $s; }
function takeInt(int $i): int { return $i; }
function fromMixed(mixed $v): string { return take($v) . takeInt($v); }
echo fromMixed(new Name());
"#;
    for target in ["macos-aarch64", "ios-arm64", "ios-sim-arm64", "linux-aarch64", "linux-x86_64"] {
        let module = super::lower_source_at_for_target(
            source,
            std::path::Path::new("main.php"),
            std::path::Path::new("."),
            crate::codegen::platform::Target::parse(target).unwrap(),
        );
        let asm = crate::codegen::generate_user_asm_from_ir(&module, false, false)
            .unwrap_or_else(|error| panic!("{target}: {error:?}"));
        let lines: Vec<&str> = asm.lines().collect();
        let branch = lines.iter().position(|line| line.contains("scalar_param_guard_cold")
            && !line.trim_end().ends_with(':')).expect("hot path branches to the cold label");
        let label = lines.iter().position(|line| line.contains("scalar_param_guard_cold")
            && line.trim_end().ends_with(':')).expect("cold label is defined");
        let marker = lines.iter().position(|line| line.contains("cold paths kept out of the hot fallthrough"));
        assert!(label > branch, "{target}: rejection must follow the hot branch");
        if let Some(marker) = marker {
            assert!(label > marker, "{target}: rejection must sit in the cold section");
        }
        assert!(asm.contains("__rt_mixed_instanceof") || asm.contains("eval_object_is_a"),
            "{target}: coercive string guard must accept Stringable objects");
    }
}

/// Rewires each `int`/`float` guard in `main` to a raw operand of `raw_op` and returns the
/// generated assembly for `target`, simulating a pass that retyped the boxed operand.
fn asm_with_raw_guard_operand(source: &str, raw_op: Op, target: &str) -> String {
    let mut module = super::lower_source_at_for_target(
        source,
        std::path::Path::new("main.php"),
        std::path::Path::new("."),
        crate::codegen::platform::Target::parse(target).unwrap(),
    );
    let main = module.functions.iter_mut().find(|function| function.flags.is_main).unwrap();
    let raw = main.instructions.iter().find(|inst| inst.op == raw_op)
        .and_then(|inst| inst.result).expect("raw constant operand");
    let mut rewired = 0;
    for inst in main.instructions.iter_mut().filter(|inst| inst.op == Op::ScalarParamGuard) {
        inst.operands[0] = raw;
        rewired += 1;
    }
    assert!(rewired > 0, "{target}: the fixture must emit a guard");
    crate::codegen::generate_user_asm_from_ir(&module, false, false)
        .unwrap_or_else(|error| panic!("{target}: {error:?}"))
}

/// A raw string or float reaching an `int`/`float` guard is converted with PHP's rules
/// (numeric scan, precision diagnostics, range refusal), never stored as its register bits.
#[test]
fn raw_string_and_float_guard_operands_are_converted_not_reinterpreted() {
    let string_source = r#"<?php
function ti(int $i): int { return $i; }
function tf(float $f): float { return $f; }
function m(mixed $v): mixed { return $v; }
echo ti(m("1.5")), tf(m("2.5"));
"#;
    let float_source = r#"<?php
function ti(int $i): int { return $i; }
function m(mixed $v): mixed { return $v; }
echo ti(m(1.5));
"#;
    for target in ["macos-aarch64", "linux-aarch64", "linux-x86_64"] {
        let asm = asm_with_raw_guard_operand(string_source, Op::ConstStr, target);
        let main = &asm[asm.find("main:").unwrap_or(0)..];
        assert!(!main.contains("scalar_param_guard_cold"), "{target}: raw operands take the static path");
        assert!(main.contains("__rt_str_to_number"), "{target}: a raw string must be scanned");
        assert!(main.contains("scalar_param_guard_static_refuse"), "{target}: a non-numeric string must throw");
        let asm = asm_with_raw_guard_operand(float_source, Op::ConstF64, target);
        let main = &asm[asm.find("main:").unwrap_or(0)..];
        assert!(main.contains("float_to_int_diag_exact"), "{target}: a raw float must go through precision diagnostics");
    }
}

/// The string conversion that follows a deferred positional guard carries the call's span.
///
/// A conversion that can warn publishes its span as the current diagnostic line, so a
/// span-less one published line 0. Inside an injected prelude body (where the call's own span
/// is compiler-generated and never published) that overwrote the user's call-site line, and a
/// later exception reported line 0.
#[test]
fn deferred_guard_string_conversion_keeps_the_call_span() {
    let module = super::lower_source(
        r#"<?php
function take(string $s): string { return $s; }
function fromMixed(mixed $v): string {
    return take($v);
}
echo fromMixed("a");
"#,
    );
    let function = module.functions.iter().find(|function| function.name == "fromMixed").unwrap();
    let guarded = function.instructions.iter().find(|inst| inst.op == Op::ScalarParamGuard)
        .map(|guard| guard.operands[0]).expect("the mixed argument is guarded");
    let conversion = function.instructions.iter()
        .find(|inst| inst.op == Op::Cast && inst.operands.first() == Some(&guarded))
        .expect("the guarded box converts to the string parameter");
    let span = conversion.span.expect("the conversion carries a span");
    assert_eq!(span.line, 4, "the conversion reports the call's line");
}

/// An accepted `string` check on an owned box costs what `main`'s unchecked conversion costs:
/// one persisted copy of the converted string (the call's own operand root) and no retained box.
///
/// The box is moved into its unwind slot instead of being retained there, and the converted
/// string, when no later check can throw, stays the owned operand the call roots. Publishing it
/// before the call made the call persist a second copy, which cost a third more allocations and
/// about 45% on a `len($words[$i & 3])` loop.
#[test]
fn accepted_string_guard_persists_the_converted_string_once() {
    let module = super::lower_source(
        r#"<?php
function take(string $s): int { return strlen($s); }
function walk(mixed $words): int { return take($words[1]); }
function walkTwo(mixed $words): int { return take2($words[1], $words[2]); }
function take2(string $a, string $b): int { return strlen($a . $b); }
echo walk(["a", "b"]), walkTwo(["a", "b", "c"]);
"#,
    );
    let function = module.functions.iter().find(|function| function.name == "walk").unwrap();
    assert_eq!(function.instructions.iter().filter(|inst| inst.op == Op::ScalarParamGuard).count(), 1);
    let value_type = |function: &crate::ir::Function, value| function.value(value).map(|value| value.ir_type);
    let string_acquires = function.instructions.iter()
        .filter(|inst| inst.op == Op::Acquire
            && inst.result.is_some_and(|value| value_type(function, value) == Some(crate::ir::IrType::Str)))
        .count();
    assert_eq!(string_acquires, 1, "the converted string is persisted once, by the call");
    // The guard reads a borrow of the element box itself, which its slot owns without an
    // `Acquire`.
    let guarded = function.instructions.iter().find(|inst| inst.op == Op::ScalarParamGuard)
        .map(|guard| guard.operands[0]).unwrap();
    let borrow = function.instructions.iter().find(|inst| inst.result == Some(guarded)).unwrap();
    assert_eq!(borrow.op, Op::Borrow);
    let element = borrow.operands[0];
    assert!(function.instructions.iter().any(|inst| inst.result == Some(element) && inst.op != Op::Acquire),
        "the guarded box is the element read, not a retained copy");
    assert!(!function.instructions.iter().any(|inst| inst.op == Op::Acquire && inst.operands == [element]),
        "the guarded box is moved into its slot, not retained");
    // A string converted before a later check that can throw is still published for it.
    let two = module.functions.iter().find(|function| function.name == "walkTwo").unwrap();
    assert!(two.instructions.iter().any(|inst| inst.op == Op::Acquire
        && inst.immediate == Some(crate::ir::Immediate::Bool(true))
        && inst.result.is_some_and(|value| value_type(two, value) == Some(crate::ir::IrType::Str))),
        "the first converted string is published before the second check");
}

/// Counts the instructions with `op` in the lowered function `name`.
fn ops_in(module: &crate::ir::Module, name: &str, op: Op) -> usize {
    let function = module
        .functions
        .iter()
        .find(|function| function.name == name)
        .unwrap_or_else(|| panic!("missing function {name}"));
    function.instructions.iter().filter(|inst| inst.op == op).count()
}

/// Verifies `new $class($v)` checks a `mixed` argument against the selected class's scalar
/// constructor parameter through fixed-class construction (one checked branch per class),
/// while typed arguments keep the single dynamic-new instruction and emit no check.
#[test]
fn dynamic_construction_guards_only_runtime_typed_scalar_arguments() {
    let module = super::lower_source(
        r#"<?php
class A { function __construct(string $s) {} }
class B extends A { function __construct(string $t) {} }
class C extends A { function __construct(?string $t) {} }
function newMixed(string $c, mixed $v) { return new $c($v); }
function newTyped(string $c, string $v, int $i) { return [new $c($v), new $c($i)]; }
newMixed("A", "a"); newTyped("A", "a", 1);
"#,
    );
    assert_eq!(ops_in(&module, "newTyped", Op::ScalarParamGuard), 0);
    assert_eq!(ops_in(&module, "newTyped", Op::ObjectNew), 0);
    assert_eq!(ops_in(&module, "newTyped", Op::DynamicObjectNewMixed), 2);
    assert_eq!(ops_in(&module, "newMixed", Op::ScalarParamGuard), 2, "one per checking class");
    assert_eq!(ops_in(&module, "newMixed", Op::ObjectNew), 2, "C keeps the generic dispatch");
    assert_eq!(ops_in(&module, "newMixed", Op::DynamicObjectNewMixed), 1);
}

/// Verifies `new $class($v)` keeps a `Reflection*` subclass on the generic dynamic-new path.
///
/// Its fixed-class construction fills the reflection metadata from literal constructor
/// operands, which a runtime-selected class never has: planning it for the scalar check made
/// the backend reject the runtime library's `ReflectionParameter::getDefaultValue()`
/// (`ReflectionClass reflection literal missing data id`) in any program declaring such a
/// subclass with a `string` constructor parameter.
#[test]
fn dynamic_construction_leaves_reflection_subclasses_to_the_generic_path() {
    let module = super::lower_source(
        r#"<?php
class Target {}
class Plain { function __construct(string $s) {} }
class Named extends ReflectionClass {
    public function __construct(string $name) { parent::__construct($name); }
}
function newMixed(string $c, mixed $v) { return new $c($v); }
echo (new Named(Target::class))->getName(), get_class(newMixed("Plain", "a"));
"#,
    );
    assert_eq!(ops_in(&module, "newMixed", Op::ScalarParamGuard), 1, "Plain is still checked");
    assert_eq!(ops_in(&module, "newMixed", Op::ObjectNew), 1, "Named keeps the generic dispatch");
    assert_eq!(ops_in(&module, "newMixed", Op::DynamicObjectNewMixed), 1);
}

/// A builtin argument is checked only where its static type can hold a value PHP does not bind
/// silently: well-typed arguments, integer arithmetic, coercively convertible arguments, and nullable, wider-than-contract
/// and variadic parameters, emit no check.
#[test]
fn builtin_arguments_are_guarded_only_where_needed() {
    let source = |directive: &str| format!(r#"<?php
{directive}
function typed(string $s, int $i, float $f, bool $b): string {{
    return chr($i) . strtoupper($s) . str_repeat($s, $i) . sqrt($f) . sqrt($i) . trim(str_pad(string: $s, length: $i));
}}
function converted(int $i, bool $b): string {{ return strtoupper($i) . chr($b); }}
function wider(mixed $v): string {{ return round($v) . substr("abc", 0, $v) . max(1, $v); }}
function boxed(mixed $v): string {{ return str_repeat($v, $v) . chr(codepoint: $v); }}
function unpacked(mixed $v): string {{ $list = [$v, $v]; return str_pad(...$list); }}
function counted(int $n): float {{
    $sum = 0.0;
    for ($i = 0; $i < $n; $i++) {{ $sum += sqrt($i + 1) + intdiv($i + $n, 2); }}
    return $sum;
}}
echo counted(3), typed("a", 1, 1.5, true), converted(1, true), wider(1), boxed(1), unpacked(2);
"#);
    let weak = super::lower_source(&source(""));
    let strict = super::lower_source(&source("declare(strict_types=1);"));
    for module in [&weak, &strict] {
        assert_eq!(scalar_predicates(module, "typed"), 0);
        assert_eq!(scalar_predicates(module, "counted"), 0, "integer arithmetic binds as an int");
        assert_eq!(scalar_predicates(module, "wider"), 0);
        assert_eq!(scalar_predicates(module, "boxed"), 3);
        assert!(scalar_predicates(module, "unpacked") > 0, "unpacked elements are checked");
    }
    assert_eq!(scalar_predicates(&weak, "converted"), 0, "PHP converts these silently");
    assert_eq!(scalar_predicates(&strict, "converted"), 2, "strict binding refuses them");
}

/// Every supported target emits the coercive null deprecation out of line, and a strict file
/// refuses `null` instead of deprecating it.
#[test]
fn builtin_null_deprecation_is_emitted_on_every_target() {
    let body = r#"
function f(mixed $v): string { return chr($v) . strtoupper($v); }
echo f(1);
"#;
    for target in ["macos-aarch64", "ios-arm64", "ios-sim-arm64", "linux-aarch64", "linux-x86_64"] {
        let asm = |directive: &str| {
            let module = super::lower_source_at_for_target(
                &format!("<?php {directive}{body}"),
                std::path::Path::new("main.php"),
                std::path::Path::new("."),
                crate::codegen::platform::Target::parse(target).unwrap(),
            );
            crate::codegen::generate_user_asm_from_ir(&module, false, false)
                .unwrap_or_else(|error| panic!("{target}: {error:?}"))
        };
        let weak = asm("");
        for parameter in ["chr(): Passing null to parameter #1 ($codepoint) of type int",
            "strtoupper(): Passing null to parameter #1 ($string) of type string"] {
            assert!(weak.contains(parameter), "{target}: {parameter}");
        }
        assert!(weak.contains("scalar_param_guard_null_bound"), "{target}: null binds after the notice");
        let strict = asm("declare(strict_types=1);");
        assert!(!strict.contains("scalar_param_guard_null_bound"), "{target}: strict mode refuses null");
        assert!(strict.contains("strtoupper(): Argument #1 ($string) must be of type string, "), "{target}");
    }
}
