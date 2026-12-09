//! Purpose:
//! End-to-end regressions for runtime eval object construction through AOT classes.
//!
//! Called from:
//! - `cargo test --test codegen_tests_eval eval_constructor` through Rust's test harness.
//! - `cargo test --test codegen_tests_eval aot_throw` for eval-declared throwables.
//!
//! Key details:
//! - Fixtures focus on constructor bridge argument binding and by-reference
//!   writeback for non-variable eval caller targets.
//! - Throw fixtures cover eval-declared `Exception` and `Error` subclasses,
//!   including rethrow and nested `try`/`catch`.
//! - A constructor bridge is called directly, one argument per PHYSICAL parameter, so the
//!   argument-frame fixture also covers the compiler-internal count and collector slots eval has
//!   to materialize on top of the PHP-visible signature.

use crate::support::{
    compile_and_run, compile_and_run_capture, compile_and_run_with_heap_debug_per_argv,
    ProgramOutput,
};

/// Concrete constructors may change parameters and visibility across native and eval parents.
#[test]
fn test_eval_constructor_overrides_concrete_parent_contracts() {
    let out = compile_and_run(r#"<?php
class NativeConcreteCtorParent { public function __construct(string $name) {} }
echo eval('class NativeConcreteCtorChild extends NativeConcreteCtorParent {
    private function __construct(int $first, int $second) { echo $first + $second, "|"; }
    public static function make(): object { return new self(2, 3); }
}
class EvalConcreteCtorParent { public function __construct(string $name) {} }
class EvalConcreteCtorChild extends EvalConcreteCtorParent {
    private function __construct(int $first, int $second) { echo $first + $second, "|"; }
    public static function make(): object { return new self(4, 5); }
}
NativeConcreteCtorChild::make(); EvalConcreteCtorChild::make(); return "done";');
"#);
    assert_eq!(out, "5|9|done");
}

/// Constructor exceptions preserve native final requirements.
#[test]
fn test_eval_constructor_overrides_preserve_required_contracts() {
    assert_constructor_contract_rejected(r#"<?php
class RequiredNativeFinalCtor { final public function __construct(string $name) {} }
eval('class RefusedNativeFinalCtor extends RequiredNativeFinalCtor { public function __construct(int $id) {} }');
"#);
}

/// Constructor exceptions preserve native abstract requirements.
#[test]
fn test_eval_constructor_overrides_preserve_abstract_contracts() {
    assert_constructor_contract_rejected(r#"<?php
abstract class RequiredNativeAbstractCtor { abstract public function __construct(string $name); }
eval('class RefusedNativeAbstractCtor extends RequiredNativeAbstractCtor { public function __construct(int $id) {} }');
"#);
}

/// A concrete native parent still carries its interface constructor contract.
#[test]
fn test_eval_constructor_overrides_preserve_native_interface_contracts() {
    assert_constructor_contract_rejected(r#"<?php
interface RequiredNativeCtorInterface { public function __construct(string $name); }
class RequiredNativeInterfaceCtor implements RequiredNativeCtorInterface { public function __construct(string $name) {} }
eval('class RefusedNativeInterfaceCtor extends RequiredNativeInterfaceCtor { public function __construct(int $id) {} }');
"#);
}

/// Native interface constructors remain required through an intermediate eval parent.
#[test]
fn test_eval_constructor_overrides_preserve_native_interface_ancestry() {
    let output = compile_and_run_capture(r#"<?php
interface RequiredNativeCtorAncestor { public function __construct(string $name); }
class RequiredNativeCtorRoot implements RequiredNativeCtorAncestor { public function __construct(string $name) {} }
eval('class RequiredEvalCtorMiddle extends RequiredNativeCtorRoot {}');
echo 'middle|';
eval('class RefusedEvalCtorLeaf extends RequiredEvalCtorMiddle { public function __construct(int $id) {} }');
"#);
    assert_eq!(output.stdout, "middle|", "{}", output.stderr);
    assert!(!output.success && output.stderr.contains("Fatal error: eval() runtime failed"), "{}", output.stderr);
}

/// Native implementations remain available through eval descendants without an override.
#[test]
fn test_eval_inherits_native_interface_implementations() {
    let out = compile_and_run(r#"<?php
interface InheritedNativeContract {
    public function __construct(string $name);
    public function label(): string;
    public string $name { get; set; }
}
class InheritedNativeImplementation implements InheritedNativeContract {
    public string $name;
    public function __construct(string $name) { $this->name = $name; }
    public function label(): string { return $this->name; }
}
eval('class InheritedEvalMiddle extends InheritedNativeImplementation {}
class InheritedEvalLeaf extends InheritedEvalMiddle {}
$box = new InheritedEvalLeaf("native");
echo $box->label(), ":", $box->name, "|";
class InheritedEvalError extends Error {}
echo (new InheritedEvalError("error"))->getMessage();');
"#);
    assert_eq!(out, "native:native|error");
}

/// A concrete eval parent still carries its interface constructor contract.
#[test]
fn test_eval_constructor_overrides_preserve_eval_interface_contracts() {
    assert_constructor_contract_rejected(r#"<?php
eval('interface RequiredEvalCtorInterface { public function __construct(string $name); }
class RequiredEvalInterfaceCtor implements RequiredEvalCtorInterface { public function __construct(string $name) {} }
class RefusedEvalInterfaceCtor extends RequiredEvalInterfaceCtor { public function __construct(int $id) {} }');
"#);
}

/// Identifies the rejected source if a required constructor contract is lost.
fn assert_constructor_contract_rejected(source: &str) {
    let output = compile_and_run_capture(source);
    assert!(!output.success, "constructor contract accepted: {source}");
    let error = format!("{}{}", output.stdout, output.stderr);
    assert!(error.contains("Fatal error: eval() runtime failed"), "{error}");
}

/// Verifies AOT constructor by-reference args write back to eval lvalue targets.
#[test]
fn test_eval_dynamic_new_constructor_by_ref_writes_back_to_lvalue_targets() {
    let out = compile_and_run(
        r#"<?php
class EvalCtorRefTargetBridge {
    public function __construct(int &$value) {
        $value = $value + 5;
    }
}

class EvalCtorRefTargetBox {
    public int $value = 3;
}

class EvalCtorRefTargetStatic {
    public static int $value = 4;
}

echo eval('$items = ["x" => "1"];
new EvalCtorRefTargetBridge($items["x"]);
echo gettype($items["x"]) . ":" . $items["x"] . "|";

$nested = ["outer" => ["inner" => "2"]];
new EvalCtorRefTargetBridge($nested["outer"]["inner"]);
echo gettype($nested["outer"]["inner"]) . ":" . $nested["outer"]["inner"] . "|";

$box = new EvalCtorRefTargetBox();
new EvalCtorRefTargetBridge($box->value);
echo gettype($box->value) . ":" . $box->value . "|";

EvalCtorRefTargetStatic::$value = "4";
new EvalCtorRefTargetBridge(EvalCtorRefTargetStatic::$value);
return gettype(EvalCtorRefTargetStatic::$value) . ":" . EvalCtorRefTargetStatic::$value;');
"#,
    );

    assert_eq!(out, "integer:6|integer:7|integer:8|integer:9");
}

/// Verifies AOT constructor by-reference args write back through named and unpacked calls.
#[test]
fn test_eval_dynamic_new_constructor_by_ref_named_and_spread_writeback() {
    let out = compile_and_run(
        r#"<?php
class EvalCtorNamedRefTargetBridge {
    public function __construct(int &$value, int $delta = 0) {
        $value = $value + $delta;
    }
}

class EvalCtorNamedRefTargetBox {
    public int $value = 4;
}

class EvalCtorNamedRefTargetStatic {
    public static mixed $value = 8;
}

echo eval('$class = "EvalCtorNamedRefTargetBridge";

$value = "2";
new $class(value: $value, delta: 3);
echo gettype($value) . ":" . $value . "|";

$items = ["x" => "4"];
new $class(...["value" => &$items["x"], "delta" => 5]);
echo gettype($items["x"]) . ":" . $items["x"] . "|";

$box = new EvalCtorNamedRefTargetBox();
new $class(delta: 6, value: $box->value);
echo gettype($box->value) . ":" . $box->value . "|";

EvalCtorNamedRefTargetStatic::$value = "8";
new $class(delta: 7, value: EvalCtorNamedRefTargetStatic::$value);
return gettype(EvalCtorNamedRefTargetStatic::$value) . ":" . EvalCtorNamedRefTargetStatic::$value;');
"#,
    );

    assert_eq!(out, "integer:5|integer:9|integer:10|integer:15");
}

/// Verifies ReflectionClass construction uses PHP by-ref semantics for eval and AOT constructors.
#[test]
fn test_eval_reflection_class_constructor_by_ref_matches_php_ref_semantics() {
    let out = compile_and_run_capture(
        r#"<?php
class EvalReflectAotCtorRefBridge {
    public function __construct(int &$value) {
        $value = $value + 5;
    }
}

echo eval('$aotRef = new ReflectionClass("EvalReflectAotCtorRefBridge");
$direct = "1";
$aotRef->newInstance($direct);
echo gettype($direct) . ":" . $direct . "|";

$argsValue = "2";
$aotRef->newInstanceArgs([&$argsValue]);
echo gettype($argsValue) . ":" . $argsValue . "|";

$argsCopy = "5";
$aotRef->newInstanceArgs([$argsCopy]);
echo gettype($argsCopy) . ":" . $argsCopy . "|";

class EvalReflectDeclaredCtorRefBridge {
    public function __construct(int &$value) {
        $value = $value + 7;
    }
}

$evalRef = new ReflectionClass("EvalReflectDeclaredCtorRefBridge");
$evalDirect = "3";
$evalRef->newInstance($evalDirect);
echo gettype($evalDirect) . ":" . $evalDirect . "|";

$evalArgsValue = "4";
$evalRef->newInstanceArgs([&$evalArgsValue]);
echo gettype($evalArgsValue) . ":" . $evalArgsValue . "|";

$evalArgsCopy = "6";
$evalRef->newInstanceArgs([$evalArgsCopy]);
return gettype($evalArgsCopy) . ":" . $evalArgsCopy;');
"#,
    );

    assert!(
        out.success,
        "program failed: stdout={:?} stderr={}",
        out.stdout, out.stderr
    );
    assert_eq!(
        out.stdout,
        "string:1|integer:7|string:5|string:3|integer:11|string:6"
    );
    for warning in [
        "EvalReflectAotCtorRefBridge::__construct(): Argument #1 ($value) must be passed by reference, value given",
        "EvalReflectDeclaredCtorRefBridge::__construct(): Argument #1 ($value) must be passed by reference, value given",
    ] {
        let count = out.stderr.matches(warning).count();
        assert!(
            count >= 2,
            "expected at least two by-ref warnings {warning:?}, saw {count}: {}",
            out.stderr
        );
    }
}

/// Verifies AOT constructor by-reference args write back refcounted string, array, and object values.
#[test]
fn test_eval_dynamic_new_constructor_by_ref_refcounted_writeback() {
    let out = compile_and_run(
        r#"<?php
class EvalCtorRefcountedPayload {
    public string $name;
    public function __construct(string $name) {
        $this->name = $name;
    }
}

class EvalCtorStringRefBridge {
    public function __construct(string &$value) {
        $value = $value . "-ctor";
    }
}

class EvalCtorArrayRefBridge {
    public function __construct(array &$items) {
        $items[0] = $items[0] . "-head";
        $items[] = "tail";
    }
}

class EvalCtorObjectRefBridge {
    public function __construct(EvalCtorRefcountedPayload &$box) {
        $box = new EvalCtorRefcountedPayload($box->name . "-ctor");
    }
}

echo eval('$text = "A";
new EvalCtorStringRefBridge($text);
echo $text . "|";

$items = ["B"];
new EvalCtorArrayRefBridge($items);
echo $items[0] . ":" . $items[1] . "|";

$box = new EvalCtorRefcountedPayload("C");
new EvalCtorObjectRefBridge($box);
return $box->name;');
"#,
    );

    assert_eq!(out, "A-ctor|B-head:tail|C-ctor");
}

/// Verifies AOT constructor by-reference variadic args write back caller variables.
#[test]
fn test_eval_dynamic_new_constructor_by_ref_variadic_writeback() {
    let out = compile_and_run(
        r#"<?php
class EvalCtorVariadicRefBridge {
    public string $label;

    public function __construct(&...$items) {
        $items[0] = $items[0] . "-ctor";
        $items[1] = $items[1] . "-tail";
        $this->label = $items[0] . ":" . $items[1];
    }
}

echo eval('$a = "A";
$b = "B";
$box = new EvalCtorVariadicRefBridge($a, $b);
echo $box->label . "|";
return $a . ":" . $b;');
"#,
    );

    assert_eq!(out, "A-ctor:B-tail|A-ctor:B-tail");
}

/// Verifies AOT constructor by-reference writeback happens before a catchable throw.
#[test]
fn test_eval_dynamic_new_constructor_by_ref_lvalue_writeback_before_throw() {
    let out = compile_and_run(
        r#"<?php
class EvalCtorThrowRefTargetBridge {
    public function __construct(int &$value) {
        $value = $value + 11;
        throw new Exception("ctor-lvalue");
    }
}

class EvalCtorThrowRefTargetBox {
    public int $value = 5;
}

echo eval('$items = ["x" => "1"];
try {
    new EvalCtorThrowRefTargetBridge($items["x"]);
    echo "bad";
} catch (Throwable $e) {
    echo get_class($e) . ":" . $e->getMessage() . ":";
}
echo gettype($items["x"]) . ":" . $items["x"] . "|";

$box = new EvalCtorThrowRefTargetBox();
try {
    new EvalCtorThrowRefTargetBridge($box->value);
    echo "bad";
} catch (Throwable $e) {
    echo get_class($e) . ":" . $e->getMessage() . ":";
}
return gettype($box->value) . ":" . $box->value;');
"#,
    );

    assert_eq!(
        out,
        "Exception:ctor-lvalue:integer:12|Exception:ctor-lvalue:integer:16"
    );
}

/// Verifies AOT constructor argument-prep fatals restore the eval bridge frame.
#[test]
fn test_eval_dynamic_new_constructor_by_ref_arg_prep_fatal_cleans_up_stack() {
    let out = compile_and_run_capture(
        r#"<?php
class EvalCtorPrepFatalNeed {}
class EvalCtorPrepFatalBridge {
    public function __construct(int &$value, EvalCtorPrepFatalNeed $need) {
        $value = $value + 1;
    }
}

echo eval('$value = "2";
new EvalCtorPrepFatalBridge($value, 123);
echo "bad";');
"#,
    );

    assert!(
        !out.success,
        "expected eval runtime fatal, stdout={:?} stderr={}",
        out.stdout, out.stderr
    );
    assert_eq!(out.stdout, "");
    assert!(
        out.stderr.contains("Fatal error: eval() runtime failed"),
        "stderr did not contain eval runtime fatal diagnostic: {}",
        out.stderr
    );
    assert!(
        !out.stderr.contains("panicked at") && !out.stderr.contains("thread '"),
        "stderr leaked a Rust panic: {}",
        out.stderr
    );
}

/// Verifies named and unpacked AOT constructor arg-prep fatals restore the eval bridge frame.
#[test]
fn test_eval_dynamic_new_constructor_by_ref_named_spread_arg_prep_fatal_cleans_up_stack() {
    let cases = [
        (
            "named",
            r#"<?php
class EvalCtorNamedPrepFatalNeed {}
class EvalCtorNamedPrepFatalBridge {
    public function __construct(int &$value, EvalCtorNamedPrepFatalNeed $need) {
        $value = $value + 1;
    }
}

echo eval('$class = "EvalCtorNamedPrepFatalBridge";
$value = "2";
new $class(value: $value, need: 123);
echo "bad";');
"#,
        ),
        (
            "spread",
            r#"<?php
class EvalCtorSpreadPrepFatalNeed {}
class EvalCtorSpreadPrepFatalBridge {
    public function __construct(int &$value, EvalCtorSpreadPrepFatalNeed $need) {
        $value = $value + 1;
    }
}

echo eval('$class = "EvalCtorSpreadPrepFatalBridge";
$value = "2";
new $class(...["value" => &$value, "need" => 123]);
echo "bad";');
"#,
        ),
    ];

    for (label, source) in cases {
        let out = compile_and_run_capture(source);
        assert!(
            !out.success,
            "{label}: expected eval runtime fatal, stdout={:?} stderr={}",
            out.stdout, out.stderr
        );
        assert_eq!(out.stdout, "", "{label}: unexpected stdout");
        assert!(
            out.stderr.contains("Fatal error: eval() runtime failed"),
            "{label}: stderr did not contain eval runtime fatal diagnostic: {}",
            out.stderr
        );
        assert!(
            !out.stderr.contains("panicked at") && !out.stderr.contains("thread '"),
            "{label}: stderr leaked a Rust panic: {}",
            out.stderr
        );
    }
}

/// Verifies an eval-side `new` of an AOT class allocates its object-owned reference cells.
///
/// The interpreter has no layout of its own: `new C()` inside eval allocates through
/// `__rt_new_by_name`, which picks the layout from a class id known only at run time. A property
/// with a reference taken to it holds a POINTER to an object-owned cell rather than a value, and
/// the property-default thunk that allocator calls stores THROUGH that pointer — so a missing
/// cell is a null store inside compiled code, a SIGSEGV with no catchable error and no eval
/// diagnostic. This is the shape a compiled framework container hits: the factory is interpreted,
/// the class it constructs is compiled.
#[test]
fn test_eval_new_allocates_owned_reference_property_cells() {
    let out = compile_and_run(
        r#"<?php
class EvalRefDefaults {
    private bool $first = true;
    private bool $second = false;
    public function bind(): void { $r = &$this->second; $r = true; }
    public function show(): string {
        return ($this->first ? "T" : "F") . ($this->second ? "T" : "F");
    }
}
$object = eval('return new EvalRefDefaults();');
echo $object->show() . "|";
$object->bind();
echo $object->show();
"#,
    );
    assert_eq!(out, "TF|TT");
}

/// Verifies eval-declared constructor by-reference args write back to lvalue targets.
#[test]
fn test_eval_declared_constructor_by_ref_writes_back_to_lvalue_targets() {
    let out = compile_and_run(
        r#"<?php
echo eval('class EvalDeclaredCtorRefTargetBridge {
    public function __construct(int &$value) {
        $value = $value + 5;
    }
}

class EvalDeclaredCtorRefTargetBox {
    public int $value = 3;
}

class EvalDeclaredCtorRefTargetStatic {
    public static mixed $value = 4;
}

$value = "1";
new EvalDeclaredCtorRefTargetBridge($value);
echo gettype($value) . ":" . $value . "|";

$items = ["x" => "2"];
new EvalDeclaredCtorRefTargetBridge($items["x"]);
echo gettype($items["x"]) . ":" . $items["x"] . "|";

$nested = ["outer" => ["inner" => "3"]];
new EvalDeclaredCtorRefTargetBridge($nested["outer"]["inner"]);
echo gettype($nested["outer"]["inner"]) . ":" . $nested["outer"]["inner"] . "|";

$box = new EvalDeclaredCtorRefTargetBox();
new EvalDeclaredCtorRefTargetBridge($box->value);
echo gettype($box->value) . ":" . $box->value . "|";

EvalDeclaredCtorRefTargetStatic::$value = "5";
new EvalDeclaredCtorRefTargetBridge(EvalDeclaredCtorRefTargetStatic::$value);
return gettype(EvalDeclaredCtorRefTargetStatic::$value) . ":" . EvalDeclaredCtorRefTargetStatic::$value;');
"#,
    );

    assert_eq!(
        out,
        "integer:6|integer:7|integer:8|integer:8|integer:10"
    );
}

/// Verifies eval-declared constructor by-reference writeback happens before catchable throw.
#[test]
fn test_eval_declared_constructor_by_ref_lvalue_writeback_before_throw() {
    let out = compile_and_run(
        r#"<?php
echo eval('class EvalDeclaredCtorThrowRefTargetBridge {
    public function __construct(int &$value) {
        $value = $value + 11;
        throw new Exception("eval-ctor-lvalue");
    }
}

class EvalDeclaredCtorThrowRefTargetBox {
    public int $value = 5;
}

$items = ["x" => "1"];
try {
    new EvalDeclaredCtorThrowRefTargetBridge($items["x"]);
    echo "bad";
} catch (Throwable $e) {
    echo get_class($e) . ":" . $e->getMessage() . ":";
}
echo gettype($items["x"]) . ":" . $items["x"] . "|";

$box = new EvalDeclaredCtorThrowRefTargetBox();
try {
    new EvalDeclaredCtorThrowRefTargetBridge($box->value);
    echo "bad";
} catch (Throwable $e) {
    echo get_class($e) . ":" . $e->getMessage() . ":";
}
return gettype($box->value) . ":" . $box->value;');
"#,
    );

    assert_eq!(
        out,
        "Exception:eval-ctor-lvalue:integer:12|Exception:eval-ctor-lvalue:integer:16"
    );
}

/// Verifies an eval child may replace an AOT array property with either PHP array shape.
#[test]
fn test_eval_child_constructor_reassigns_aot_array_property_shape() {
    let out = compile_and_run(
        r#"<?php
class EvalArrayShapeAotParent {
    protected $items = [];

    public function selected(): string {
        return $this->items["selected"] ? "yes" : "no";
    }
}

echo eval('class EvalArrayShapeRuntimeChild extends EvalArrayShapeAotParent {
    public function __construct() {
        $this->items = ["selected" => true];
    }
}

$child = new EvalArrayShapeRuntimeChild();
return $child->selected();');
"#,
    );

    assert_eq!(out, "yes");
}

/// Verifies an eval child preserves the storage shape expected by later AOT property writes.
#[test]
fn test_eval_child_empty_array_property_accepts_aot_string_key_write() {
    let out = compile_and_run(
        r#"<?php
class EvalArrayShapeWriteAotParent {
    protected array $items = [];

    public function put(string $key, object $value): void {
        $this->items[$key] = $value;
    }

    public function has(string $key): bool {
        return isset($this->items[$key]);
    }
}

$child = eval('class EvalArrayShapeWriteRuntimeChild extends EvalArrayShapeWriteAotParent {
    public function __construct() {
        $this->items = [];
    }
}

return new EvalArrayShapeWriteRuntimeChild();');
$child->put("service", new stdClass());
echo $child->has("service") ? "yes" : "no";
"#,
    );

    assert_eq!(out, "yes");
}

/// An eval `new` into an AOT constructor reports the frame the PHP source declares.
///
/// A constructor bridge is reached the same way a method bridge is: eval supplies one argument
/// per PHYSICAL parameter, including the compiler-internal argument count and, when the source
/// declares no variadic of its own, the hidden surplus collector whose first element carries
/// that count. The two shapes are covered separately because they materialize different hidden
/// slots, and each is exercised with the optional both omitted and supplied plus a surplus tail.
#[test]
fn test_eval_aot_constructor_frames_follow_the_declared_signature() {
    let out = compile_and_run(
        r#"<?php
class EvalCtorVariadicFrameShape {
    public string $tally = "";

    public function __construct($first, $second = 5, ...$rest) {
        $this->tally = func_num_args() . ":" . implode(",", func_get_args())
            . ":" . implode(",", $rest);
    }
}

class EvalCtorCollectorFrameShape {
    public string $tally = "";

    public function __construct($first, $second = 5) {
        $this->tally = func_num_args() . ":" . implode(",", func_get_args());
    }
}

echo eval('$a = new EvalCtorVariadicFrameShape(1);
echo $a->tally, "|";
$b = new EvalCtorVariadicFrameShape(1, 2, 3, 4);
echo $b->tally, "|";
$c = new EvalCtorCollectorFrameShape(1);
echo $c->tally, "|";
$d = new EvalCtorCollectorFrameShape(1, 2, 3);
echo $d->tally, "|";
$e = new EvalCtorCollectorFrameShape(first: 1);
return $e->tally;');
"#,
    );

    assert_eq!(out, "1:1:|4:1,2,3,4:3,4|1:1|3:1,2,3|1:1");
}

/// An eval `new` into an AOT constructor whose optional default has NO eval representation still
/// sees the optional as optional, and still reports the real argument count.
///
/// Same contract as the method fixture in `tests/codegen/eval_callables.rs`, on the constructor
/// registration path, which registers its own shape through its own ABI entry point. The default
/// nests twenty array levels deep, past `MAX_NATIVE_DEFAULT_CONSTANT_DEPTH`, so no default is
/// registered for `$second`; an enum-case default is unrepresentable for the same reason. Without
/// the explicit shape, `new EvalCtorUnrepresentableDefault(1)` would be rejected as missing a
/// mandatory argument, and the hidden collector would carry no count for `func_num_args()`.
///
/// The named-argument call at the end also pins that no hidden slot became reachable by name in
/// the process: hidden slots register the empty name, and a PHP parameter name is never empty.
#[test]
fn test_eval_aot_constructor_optional_default_without_an_eval_representation_stays_optional() {
    let out = compile_and_run(
        r#"<?php
class EvalCtorUnrepresentableDefault {
    public string $tally = "";

    public function __construct($first, $second = [[[[[[[[[[[[[[[[[[[[1]]]]]]]]]]]]]]]]]]]]) {
        $this->tally = func_num_args() . ":" . count(func_get_args()) . ":" . count($second);
    }
}

echo eval('$a = new EvalCtorUnrepresentableDefault(1);
echo $a->tally, "|";
$b = new EvalCtorUnrepresentableDefault(1, [7, 8, 9]);
echo $b->tally, "|";
$c = new EvalCtorUnrepresentableDefault(first: 1);
return $c->tally;');
"#,
    );

    assert_eq!(out, "1:1:1|2:2:3|1:1:1");
}

/// AOT throw statements defer Throwable validation for classes introduced by an earlier eval.
#[test]
fn test_aot_throw_accepts_eval_declared_throwable_class() {
    let out = compile_and_run(r#"<?php
eval('class EvalThrownRuntimeException extends RuntimeException {}');
try { $unused = true ? throw new EvalThrownRuntimeException('expression') : null; } catch (Exception $error) { echo $error->getMessage(), '|'; }
$through_local = new EvalThrownRuntimeException('local');
try { throw $through_local; } catch (Exception $error) { echo $error->getMessage(), '|'; }
try { throw new EvalThrownRuntimeException('direct'); } catch (Exception $error) { echo $error->getMessage(); }
"#);
    assert_eq!(out, "expression|local|direct");
}

/// PHP still raises a catchable `Error` if eval has widened a non-object throw operand to Mixed.
/// Invalid Mixed throws raise PHP Error with distinct non-object and non-Throwable diagnostics.
///
/// php -n 8.5 names the two failures differently and raises `Error`, not `TypeError`: a scalar
/// gives "Can only throw objects", an ordinary object "Cannot throw objects that do not implement
/// Throwable".
#[test]
fn test_aot_throw_runtime_checks_eval_mixed_values_are_throwable() {
    let out = compile_and_run(r#"<?php
eval('$scalar = 42; $plain_object = new stdClass();');
try { throw $scalar; } catch (Error $error) { echo get_class($error), ':', $error->getMessage(), '|'; }
try { throw $plain_object; } catch (Error $error) { echo get_class($error), ':', $error->getMessage(), '|'; }
try { $unused = true ? throw $scalar : null; } catch (Error $error) { echo get_class($error), ':', $error->getMessage(), '|'; }
try { $unused = true ? throw $plain_object : null; } catch (Error $error) { echo get_class($error), ':', $error->getMessage(); }
"#);
    assert_eq!(out, "Error:Can only throw objects|Error:Cannot throw objects that do not implement Throwable|Error:Can only throw objects|Error:Cannot throw objects that do not implement Throwable");
}

/// An eval-declared class that extends Error is throwable and is not an Exception.
#[test]
fn test_aot_throw_accepts_eval_declared_error_subclass() {
    let out = compile_and_run(r#"<?php
eval('class EvalThrownError extends Error {}');
try { throw new EvalThrownError('direct'); } catch (Exception $error) { echo 'exception|'; } catch (Error $error) { echo $error->getMessage(), '|'; }
$through_local = new EvalThrownError('local');
try { throw $through_local; } catch (Error $error) { echo $error->getMessage(), '|'; }
try { $unused = true ? throw new EvalThrownError('expression') : null; } catch (Throwable $error) { echo $error->getMessage(); }
"#);
    assert_eq!(out, "direct|local|expression");
}

/// Rethrowing a caught eval-declared throwable reaches the outer handler.
#[test]
fn test_aot_throw_rethrows_eval_declared_throwable() {
    let out = compile_and_run(r#"<?php
eval('class EvalRethrownException extends Exception {}');
try {
    try {
        throw new EvalRethrownException('once');
    } catch (Exception $error) {
        echo 'inner:', $error->getMessage(), '|';
        throw $error;
    }
} catch (Exception $error) {
    echo 'outer:', $error->getMessage();
}
"#);
    assert_eq!(out, "inner:once|outer:once");
}

/// Nested try/catch distinguishes eval-declared Exception and Error subclasses.
#[test]
fn test_aot_throw_nests_try_around_eval_declared_throwables() {
    let out = compile_and_run(r#"<?php
eval('class EvalNestedException extends Exception {} class EvalNestedError extends Error {}');
try {
    try {
        throw new EvalNestedException('inner');
    } catch (Exception $error) {
        echo 'inner:', $error->getMessage(), '|';
    }
    $outer = new EvalNestedError('outer');
    throw $outer;
} catch (Exception $error) {
    echo 'missed-exception|';
} catch (Error $error) {
    echo 'outer:', $error->getMessage(), '|';
}
try {
    try {
        throw new EvalNestedError('bubble');
    } catch (Exception $error) {
        echo 'missed-inner|';
    }
} catch (Error $error) {
    echo 'bubbled:', $error->getMessage();
}
"#);
    assert_eq!(out, "inner:inner|outer:outer|bubbled:bubble");
}

/// Surplus arguments to `new $c(...)` in a program with an eval context still run the constructor.
///
/// Outside eval, a surplus site used to miss the compiled ladder and allocate by name with no
/// constructor; with an eval context the miss went to the eval bridge instead, which happened to
/// construct correctly. The compiled ladder now matches the class itself, so this pins that the
/// eval-context program keeps PHP's answer on both the compiled site and the eval-side site.
#[test]
fn test_eval_constructor_dynamic_new_ignores_surplus_arguments() {
    let out = compile_and_run(r#"<?php
class EvalSurplusCtor { public function __construct(string $s) { echo "ctor ", $s, "\n"; } }
function evalSurplusNew(string $c) { $o = new $c("compiled", 2); echo get_class($o), "\n"; }
evalSurplusNew("EvalSurplusCtor");
eval('$c = "EvalSurplusCtor"; $o = new $c("in-eval", 3); echo get_class($o), "\n";');
"#);
    assert_eq!(out, "ctor compiled\nEvalSurplusCtor\nctor in-eval\nEvalSurplusCtor\n");
}

/// Live heap blocks the heap-debug summary reports at exit; `clean` is zero.
fn eval_bridge_live_blocks(out: &ProgramOutput) -> usize {
    if out.stderr.contains("HEAP DEBUG: leak summary: clean") {
        return 0;
    }
    let marker = "HEAP DEBUG: leak summary: live_blocks=";
    let start = out
        .stderr
        .find(marker)
        .unwrap_or_else(|| panic!("no leak summary in: {}", out.stderr))
        + marker.len();
    out.stderr[start..]
        .split(|c: char| !c.is_ascii_digit())
        .next()
        .and_then(|digits| digits.parse().ok())
        .unwrap_or_else(|| panic!("unreadable leak summary in: {}", out.stderr))
}

/// A `callable` argument eval hands to a compiled constructor, method or static method is
/// released once the call returns.
///
/// The bridges cast the eval value into a descriptor the callee only borrows: a runtime adapter
/// that retains the eval closure (or the boxed string), or a bound descriptor for
/// `[$obj, 'm']`. Nothing released it, so every `new C(fn …)` from eval leaked five blocks and
/// every `new C('is_int')` three, whether or not the callee kept the callable (Symfony's
/// `CallbackFilterIterator` and `Holder(Iterator, callable)` shapes). The `[$obj, 'm']` cast
/// also dropped the index and element boxes it read the array through. Measured as a SLOPE:
/// the live blocks after one iteration must equal those after six. Expected stdout is
/// `php -n` 8.5's.
#[test]
fn test_eval_callable_arguments_to_compiled_calls_are_released() {
    let source = r#"<?php
class EvalCallableArgHolder {
    public $c;
    public function __construct(callable $c) { $this->c = $c; }
    public function run($v) { return ($this->c)($v); }
}
class EvalCallableArgDrop { public function __construct(callable $c) {} }
class EvalCallableArgSvc {
    public function call(callable $c) { return $c(3); }
    public static function apply(callable $c, $v) { return $c($v); }
}
class EvalCallableArgTwice { public function m($v) { return $v * 2; } }
$keep = new EvalCallableArgHolder(fn($v) => $v);
new EvalCallableArgDrop('is_int');
echo $keep->run(1), (new EvalCallableArgSvc())->call('abs'), EvalCallableArgSvc::apply('abs', -2), "\n";
eval('$n = (int) $argv[1];
$s = new EvalCallableArgSvc();
$t = new EvalCallableArgTwice();
$out = "";
for ($i = 0; $i < $n; $i++) {
    $out = "";
    $h = new EvalCallableArgHolder(fn($v) => $v + 1); $out .= $h->run(1) . ",";
    $h = new EvalCallableArgHolder("strtoupper"); $out .= $h->run("a") . ",";
    $h = new EvalCallableArgHolder([$t, "m"]);
    new EvalCallableArgDrop(fn($v) => $v > 1);
    new EvalCallableArgDrop("is_int");
    $out .= $s->call(fn($v) => $v * 10) . ",";
    $out .= $s->call("strrev") . ",";
    $out .= EvalCallableArgSvc::apply(fn($v) => $v . "!", "x") . ",";
    $out .= EvalCallableArgSvc::apply("strrev", "ab") . ",";
    unset($h);
}
echo $out, "\n";');
"#;
    let outs = compile_and_run_with_heap_debug_per_argv(source, &[&["1"], &["6"]]);
    for out in &outs {
        assert!(out.success, "stdout={:?} stderr={}", out.stdout, out.stderr);
        assert_eq!(out.stdout, "132\n2,A,30,3,x!,ba,\n", "{}", out.stderr);
    }
    assert_eq!(
        eval_bridge_live_blocks(&outs[0]),
        eval_bridge_live_blocks(&outs[1]),
        "live blocks grew with the iteration count\nonce: {}\nsix times: {}",
        outs[0].stderr,
        outs[1].stderr
    );
}
