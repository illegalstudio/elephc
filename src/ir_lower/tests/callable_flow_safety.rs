//! Purpose:
//! Structural regressions for callable target joins, descriptor spreads, and descriptor-only
//! Traversable argument specialization.
//!
//! Called from:
//! - `cargo test` through the AST-to-EIR unit test module.
//!
//! Key details:
//! - Fixtures declare `Closure` parameters, which keep the descriptor ABI these tests pin; a
//!   declared `callable` keeps the PHP value it receives instead (`PhpType::DeclaredCallable`).
//! - A checker-approved `Callable` parameter operand must already be a descriptor in EIR.
//! - Descriptor invocations may walk Traversable spreads without direct-call specialization.
//! - Container cleanup reaches user code only when its stored values can own objects or closures.

/// Eval-only magic argument arrays contain runtime callbacks rather than the empty inference seed.
#[test]
fn eval_only_magic_callbacks_use_materialized_elements_on_every_target() {
    use crate::{ir::Op, types::PhpType};
    let source = r#"<?php
class EvalOnlyMagicArguments {
    public function __call(string $name, array $arguments): mixed { return $arguments[0](); }
    public static function __callStatic(string $name, array $arguments): mixed { return $arguments[0](); }
}
class EvalOnlyUntypedMagicArguments {
    public function __call($name, $arguments): mixed { return $arguments[0](); }
    public static function __callStatic($name, $arguments): mixed { return $arguments[0](); }
}
"#;
    for target in ["macos-aarch64", "ios-arm64", "ios-sim-arm64", "linux-aarch64", "linux-x86_64"] {
        let module = super::lower_source_at_for_target(source, std::path::Path::new("main.php"),
            std::path::Path::new("."), crate::codegen::platform::Target::parse(target).unwrap());
        // Changed invariant (branch commit 7a0f5064d3, `eir_signature_with_php_param_contracts`):
        // every `__callStatic` body takes `$arguments` as `array<mixed>`, declared or not, because
        // each route into it (typed site, `mixed` receiver, eval-only hook) passes a plain array
        // and a body specialized to one element layout read the other's words as values. Only
        // the instance `__call` keeps the boxed `Mixed` contract.
        for (class, expected) in [("EvalOnlyMagicArguments", PhpType::Array(Box::new(PhpType::Mixed))),
            ("EvalOnlyUntypedMagicArguments", PhpType::Array(Box::new(PhpType::Mixed)))] {
            for method in ["__call", "__callStatic"] {
                let function = module.class_methods.iter().find(|function|
                    function.name == format!("{class}::{method}")).unwrap();
                let arguments = function.params.iter().find(|parameter| parameter.name == "arguments").unwrap();
                let expected = if method == "__call" { PhpType::Mixed } else { expected.clone() };
                assert_eq!(arguments.php_type, expected, "{target}: {class}::{method}");
                if expected != PhpType::Mixed {
                    assert!(function.instructions.iter().any(|instruction|
                        instruction.op == Op::ArrayGet && instruction.result_php_type == PhpType::Mixed),
                        "{target}: {method} must load the supplied callback");
                }
                let invoke = function.instructions.iter().find(|instruction|
                    instruction.op == Op::CallableDescriptorInvoke).unwrap();
                assert_eq!(function.value(invoke.operands[0]).unwrap().php_type, PhpType::Mixed,
                    "{target}: {class}::{method} must invoke the runtime value");
            }
        }
        crate::codegen::generate_user_asm_from_ir(&module, false, false)
            .unwrap_or_else(|error| panic!("{target}: {error:?}"));
    }
}

/// Typed scalar containers cannot run PHP cleanup hooks, while nested object and callable
/// containers can release user-observable owners.
#[test]
fn callable_fact_cleanup_classification_inspects_container_values() {
    use crate::types::PhpType;

    let scalar_indexed = PhpType::Array(Box::new(PhpType::Int));
    let scalar_hash = PhpType::AssocArray {
        key: Box::new(PhpType::Str),
        value: Box::new(PhpType::Int),
    };
    let nested_object = PhpType::Array(Box::new(PhpType::AssocArray {
        key: Box::new(PhpType::Str),
        value: Box::new(PhpType::Object("CleanupProbe".to_string())),
    }));
    let nested_callable = PhpType::AssocArray {
        key: Box::new(PhpType::Str),
        value: Box::new(PhpType::Array(Box::new(PhpType::Callable))),
    };

    assert!(!super::super::context::php_type_cleanup_may_invoke_user_code(
        &scalar_indexed,
    ));
    assert!(!super::super::context::php_type_cleanup_may_invoke_user_code(
        &scalar_hash,
    ));
    assert!(super::super::context::php_type_cleanup_may_invoke_user_code(
        &nested_object,
    ));
    assert!(super::super::context::php_type_cleanup_may_invoke_user_code(
        &nested_callable,
    ));
}

/// Identical static callable-array targets survive an `if` join as descriptor operands.
#[test]
fn matching_branch_callable_arrays_lower_to_descriptors_on_every_target() {
    use crate::ir::Op;
    use crate::types::PhpType;

    let source = r#"<?php
class JoinedCallableTarget { public static function hit(): int { return 7; } }
function consumeJoinedCallable(Closure $callback): int { return $callback(); }
function invokeJoinedCallable(int $choice): int {
    if ($choice > 0) {
        $callback = [JoinedCallableTarget::class, 'hit'];
    } else {
        $callback = [JoinedCallableTarget::class, 'hit'];
    }
    return consumeJoinedCallable($callback);
}
echo invokeJoinedCallable($argc);
"#;
    for target in [
        "macos-aarch64",
        "ios-arm64",
        "ios-sim-arm64",
        "linux-aarch64",
        "linux-x86_64",
    ] {
        let module = super::lower_source_at_for_target(
            source,
            std::path::Path::new("main.php"),
            std::path::Path::new("."),
            crate::codegen::platform::Target::parse(target).unwrap(),
        );
        let function = module
            .functions
            .iter()
            .find(|function| function.name == "invokeJoinedCallable")
            .unwrap();
        let call = function
            .instructions
            .iter()
            .find(|instruction| instruction.op == Op::Call)
            .unwrap();
        assert_eq!(
            function.value(call.operands[0]).unwrap().php_type.codegen_repr(),
            PhpType::Callable,
            "{target}: the joined callable array must cross the parameter boundary as a descriptor",
        );
        assert!(
            function
                .instructions
                .iter()
                // A joined callable ARRAY is normalized into an array-kind descriptor at the call
                // boundary (`NormalizeCallable`, branch commit 7a0f5064d3) or built as an
                // array-origin descriptor (`CallableArrayNew`, main's lowering).
                .any(|instruction| matches!(
                    instruction.op,
                    Op::NormalizeCallable | Op::CallableArrayNew
                )),
            "{target}: the static callable-array target must materialize an array-kind descriptor",
        );
    }
}

/// An untouched instance callable keeps its one pre-split captured receiver after the join.
#[test]
fn preexisting_instance_callable_survives_an_untouched_join_on_every_target() {
    use crate::ir::Op;
    use crate::types::PhpType;

    let source = r#"<?php
class PrejoinedCallableTarget { public function hit(): int { return 7; } }
function consumePrejoinedCallable(Closure $callback): int { return $callback(); }
function invokePrejoinedCallable(int $choice): int {
    $callback = [new PrejoinedCallableTarget(), 'hit'];
    if ($choice > 0) { $marker = 1; } else { $marker = 2; }
    return consumePrejoinedCallable($callback) + $marker;
}
echo invokePrejoinedCallable($argc);
"#;
    for target in [
        "macos-aarch64",
        "ios-arm64",
        "ios-sim-arm64",
        "linux-aarch64",
        "linux-x86_64",
    ] {
        let module = super::lower_source_at_for_target(
            source,
            std::path::Path::new("main.php"),
            std::path::Path::new("."),
            crate::codegen::platform::Target::parse(target).unwrap(),
        );
        let function = module
            .functions
            .iter()
            .find(|function| function.name == "invokePrejoinedCallable")
            .unwrap();
        let call = function
            .instructions
            .iter()
            .find(|instruction| instruction.op == Op::Call)
            .unwrap();
        assert_eq!(
            function.value(call.operands[0]).unwrap().php_type.codegen_repr(),
            PhpType::Callable,
            "{target}: the pre-split captured receiver must remain a descriptor source",
        );
    }
}

/// A dynamic spread of descriptor values projects a `Callable` operand, never a raw array.
#[test]
fn callable_descriptor_spreads_lower_callable_operands_on_every_target() {
    use crate::ir::Op;
    use crate::types::PhpType;

    let source = r#"<?php
class SpreadDescriptorTarget { public static function hit(): int { return 9; } }
function consumeSpreadDescriptor(Closure $callback): int { return $callback(); }
function invokeSpreadDescriptor(array $callbacks): int {
    return consumeSpreadDescriptor(...$callbacks);
}
echo invokeSpreadDescriptor([SpreadDescriptorTarget::hit(...)]);
"#;
    for target in [
        "macos-aarch64",
        "ios-arm64",
        "ios-sim-arm64",
        "linux-aarch64",
        "linux-x86_64",
    ] {
        let module = super::lower_source_at_for_target(
            source,
            std::path::Path::new("main.php"),
            std::path::Path::new("."),
            crate::codegen::platform::Target::parse(target).unwrap(),
        );
        let function = module
            .functions
            .iter()
            .find(|function| function.name == "invokeSpreadDescriptor")
            .unwrap();
        let call = function
            .instructions
            .iter()
            .find(|instruction| {
                if instruction.op != Op::Call {
                    return false;
                }
                let Some(crate::ir::Immediate::Data(callee)) = instruction.immediate else {
                    return false;
                };
                crate::names::php_symbol_key(
                    module.data.function_names[callee.as_raw() as usize]
                        .trim_start_matches('\\'),
                ) == crate::names::php_symbol_key("consumeSpreadDescriptor")
            })
            .expect("the spread guard's exception constructor must not hide the target call");
        assert_eq!(
            function.value(call.operands[0]).unwrap().php_type.codegen_repr(),
            PhpType::Callable,
            "{target}: unpacking array<Callable> must keep descriptor storage",
        );
        assert!(
            function.instructions.iter().any(|instruction| {
                // `NormalizeCallable` is the validating extraction: it resolves every callable
                // spelling and refuses a non-callable box (a bare unbox did not).
                instruction.op == Op::NormalizeCallable
                    && instruction.result_php_type.codegen_repr() == PhpType::Callable
            }),
            "{target}: a boxed spread projection must be validated as a descriptor",
        );
    }
}

/// A tracked instance callable array remains admissible at a resolved Callable boundary.
#[test]
fn tracked_instance_callable_array_crosses_resolved_function_boundary_on_every_target() {
    use crate::ir::Op;
    use crate::types::PhpType;

    let source = r#"<?php
class ResolvedArrayTarget { public function hit(): int { return 11; } }
function consumeResolvedArray(Closure $callback): int { return $callback(); }
function invokeResolvedArray(): int {
    $callback = [new ResolvedArrayTarget(), 'hit'];
    return consumeResolvedArray($callback);
}
function invokeResolvedLiteral(): int {
    return consumeResolvedArray([new ResolvedArrayTarget(), 'hit']);
}
echo invokeResolvedArray(), invokeResolvedLiteral();
"#;
    for target in [
        "macos-aarch64",
        "ios-arm64",
        "ios-sim-arm64",
        "linux-aarch64",
        "linux-x86_64",
    ] {
        let module = super::lower_source_at_for_target(
            source,
            std::path::Path::new("main.php"),
            std::path::Path::new("."),
            crate::codegen::platform::Target::parse(target).unwrap(),
        );
        for name in ["invokeResolvedArray", "invokeResolvedLiteral"] {
            let function = module
                .functions
                .iter()
                .find(|function| function.name == name)
                .unwrap();
            let call = function
                .instructions
                .iter()
                .find(|instruction| instruction.op == Op::Call)
                .unwrap();
            assert_eq!(
                function.value(call.operands[0]).unwrap().php_type.codegen_repr(),
                PhpType::Callable,
                "{target}/{name}: the proven callable array must materialize before the call",
            );
            assert!(
                function
                    .instructions
                    .iter()
                    // `NormalizeCallable` (branch commit 7a0f5064d3) or `CallableArrayNew` (main).
                    .any(|instruction| matches!(
                        instruction.op,
                        Op::NormalizeCallable | Op::CallableArrayNew
                    )),
                "{target}/{name}: the instance target must become an array-kind descriptor",
            );
        }
    }
}

/// Untyped function and method FCC targets reach descriptor invocation with Traversable spreads.
#[test]
fn untyped_descriptor_targets_accept_traversable_spreads_on_every_target() {
    use crate::ir::Op;

    let source = r#"<?php
class DescriptorValues implements IteratorAggregate {
    public function getIterator(): Traversable { yield 5; }
}
function descriptorFunction($value): int { return $value; }
class DescriptorMethods {
    public function instanceValue($value): int { return $value; }
    public static function staticValue($value): int { return $value; }
}
function invokeDescriptorTargets(Traversable $values, DescriptorMethods $methods): int {
    return call_user_func(descriptorFunction(...), ...$values)
        + call_user_func($methods->instanceValue(...), ...$values)
        + call_user_func(DescriptorMethods::staticValue(...), ...$values);
}
echo invokeDescriptorTargets(new DescriptorValues(), new DescriptorMethods());
"#;
    for target in [
        "macos-aarch64",
        "ios-arm64",
        "ios-sim-arm64",
        "linux-aarch64",
        "linux-x86_64",
    ] {
        let module = super::lower_source_at_for_target(
            source,
            std::path::Path::new("main.php"),
            std::path::Path::new("."),
            crate::codegen::platform::Target::parse(target).unwrap(),
        );
        let function = module
            .functions
            .iter()
            .find(|function| function.name == "invokeDescriptorTargets")
            .unwrap();
        assert_eq!(
            function
                .instructions
                .iter()
                .filter(|instruction| instruction.op == Op::CallableDescriptorInvoke)
                .count(),
            3,
            "{target}: every untyped FCC target must use descriptor-aware Traversable unpacking",
        );
    }
}

/// Descriptor planning defers runtime spread keys and their projected value types to the binder.
#[test]
fn descriptor_spread_keys_and_object_values_remain_runtime_bound_on_every_target() {
    use crate::ir::Op;

    let source = r#"<?php
class DescriptorMarker {}
class NamedDescriptorValues implements IteratorAggregate {
    public function getIterator(): Traversable { yield 'left' => new DescriptorMarker(); }
}
function joinDescriptorMarkers(DescriptorMarker $left, DescriptorMarker $right): string {
    return 'joined';
}
function invokeNamedDescriptor(
    Closure $callback,
    Traversable $values,
    DescriptorMarker $right,
): string {
    return call_user_func($callback, ...$values, right: $right);
}
echo invokeNamedDescriptor(
    joinDescriptorMarkers(...),
    new NamedDescriptorValues(),
    new DescriptorMarker(),
);
"#;
    for target in [
        "macos-aarch64",
        "ios-arm64",
        "ios-sim-arm64",
        "linux-aarch64",
        "linux-x86_64",
    ] {
        let module = super::lower_source_at_for_target(
            source,
            std::path::Path::new("main.php"),
            std::path::Path::new("."),
            crate::codegen::platform::Target::parse(target).unwrap(),
        );
        let function = module
            .functions
            .iter()
            .find(|function| function.name == "invokeNamedDescriptor")
            .unwrap();
        assert!(
            function
                .instructions
                .iter()
                .any(|instruction| instruction.op == Op::CallableDescriptorInvoke),
            "{target}: the runtime-keyed spread must reach the descriptor binder",
        );
        assert!(
            function
                .instructions
                .iter()
                .any(|instruction| instruction.op == Op::IterStart),
            "{target}: the Traversable source must retain its runtime key walk",
        );
    }
}
