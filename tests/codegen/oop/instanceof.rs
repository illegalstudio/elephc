//! Purpose:
//! Integration or regression tests for end-to-end codegen coverage of object-oriented PHP instanceof, including instanceof classes and unknown target, instanceof inheritance and interfaces, and instanceof self parent and late static.
//!
//! Called from:
//! - `cargo test` through Rust's test harness.
//!
//! Key details:
//! - Inline PHP fixtures are compiled to native binaries and assertions compare stdout or expected failures.

use super::*;

/// Tests instanceof with known class names, unknown class names, and non-object LHS.
#[test]
fn test_instanceof_classes_and_unknown_target() {
    let out = compile_and_run(
        r#"<?php
class A {}
class B {}
$a = new A();
echo ($a instanceof A) ? "T" : "F";
echo ($a instanceof B) ? "T" : "F";
echo (42 instanceof A) ? "T" : "F";
echo ($a instanceof Missing) ? "T" : "F";
"#,
    );
    assert_eq!(out, "TFFF");
}

/// Tests instanceof with class inheritance hierarchies and interface implementations.
#[test]
fn test_instanceof_inheritance_and_interfaces() {
    let out = compile_and_run(
        r#"<?php
interface Named {
    public function name();
}

interface Entity extends Named {
    public function id();
}

class Base {}

class User extends Base implements Entity {
    public function name() { return "user"; }
    public function id() { return 1; }
}

$user = new User();
$base = new Base();
echo ($user instanceof User) ? "T" : "F";
echo ($user instanceof Base) ? "T" : "F";
echo ($user instanceof Entity) ? "T" : "F";
echo ($user instanceof Named) ? "T" : "F";
echo ($base instanceof User) ? "T" : "F";
"#,
    );
    assert_eq!(out, "TTTTF");
}

/// Tests instanceof with self, static, and parent keywords in class methods.
#[test]
fn test_instanceof_self_parent_and_late_static() {
    let out = compile_and_run(
        r#"<?php
class Base {
    public function check(Base $x) {
        echo ($x instanceof self) ? "S" : "s";
        echo ($x instanceof static) ? "T" : "t";
    }
}

class Child extends Base {
    public function checkParent(Base $x) {
        echo ($x instanceof parent) ? "P" : "p";
    }
}

$base = new Base();
$child = new Child();
$base->check($child);
$child->check($base);
$child->checkParent($child);
"#,
    );
    assert_eq!(out, "STStP");
}

/// Verifies that the LHS object expression is evaluated exactly once by calling a
/// factory method with observable side effects.
#[test]
fn test_instanceof_lhs_evaluates_once() {
    let out = compile_and_run(
        r#"<?php
class Item {}

class Factory {
    public $count = 0;

    public function make() {
        $this->count = $this->count + 1;
        return new Item();
    }
}

$factory = new Factory();
echo ($factory->make() instanceof Item) ? "T" : "F";
echo $factory->count;
"#,
    );
    assert_eq!(out, "T1");
}

/// Tests instanceof against mixed-type values and nullable object return types.
#[test]
fn test_instanceof_handles_mixed_and_nullable_object_values() {
    let out = compile_and_run(
        r#"<?php
interface Named {}
class User implements Named {}

function id(mixed $value): mixed {
    return $value;
}

function maybe(bool $flag): ?User {
    if ($flag) {
        return new User();
    }
    return null;
}

$mixedObject = id(new User());
$mixedScalar = id(7);
echo ($mixedObject instanceof User) ? "T" : "F";
echo ($mixedObject instanceof Named) ? "T" : "F";
echo ($mixedScalar instanceof User) ? "T" : "F";
echo (maybe(true) instanceof User) ? "T" : "F";
echo (maybe(false) instanceof User) ? "T" : "F";
"#,
    );
    assert_eq!(out, "TTFTF");
}

/// Tests dynamic instanceof with string variables naming classes and interfaces,
/// including case-insensitive lookup and absolute names.
#[test]
fn test_dynamic_instanceof_string_class_and_interface_targets() {
    let out = compile_and_run(
        r#"<?php
interface Named {}
class User implements Named {}
class Other {}

$user = new User();
$className = "User";
$interfaceName = "Named";
$otherName = "Other";
$lowerName = "user";
$absoluteName = "\\User";
$missing = "Missing";

echo ($user instanceof $className) ? "T" : "F";
echo ($user instanceof $interfaceName) ? "T" : "F";
echo ($user instanceof $otherName) ? "T" : "F";
echo ($user instanceof $lowerName) ? "T" : "F";
echo ($user instanceof $absoluteName) ? "T" : "F";
echo ($user instanceof $missing) ? "T" : "F";
"#,
    );
    assert_eq!(out, "TTFTTF");
}

/// Tests dynamic instanceof with string variables naming namespaced classes.
#[test]
fn test_dynamic_instanceof_namespaced_string_targets() {
    let out = compile_and_run(
        r#"<?php
namespace App;
class User {}

$user = new User();
$localName = "User";
$qualifiedName = "App\\User";
$absoluteName = "\\App\\User";

echo ($user instanceof $localName) ? "T" : "F";
echo ($user instanceof $qualifiedName) ? "T" : "F";
echo ($user instanceof $absoluteName) ? "T" : "F";
"#,
    );
    assert_eq!(out, "FTT");
}

/// Tests dynamic instanceof with a string naming an interface that the object
/// implements transitively through a child interface.
#[test]
fn test_dynamic_instanceof_transitive_interface_string_target() {
    let out = compile_and_run(
        r#"<?php
interface Root {}
interface Child extends Root {}
class User implements Child {}

$user = new User();
$target = "Root";
echo ($user instanceof $target) ? "T" : "F";
"#,
    );
    assert_eq!(out, "T");
}

/// Tests that when the target of dynamic instanceof is an object (not a string),
/// the runtime class of the target object is used for the check.
#[test]
fn test_dynamic_instanceof_object_target_uses_target_runtime_class() {
    let out = compile_and_run(
        r#"<?php
class A {}
class B {}

$a = new A();
$targetA = new A();
$targetB = new B();

echo ($a instanceof $targetA) ? "T" : "F";
echo ($a instanceof $targetB) ? "T" : "F";
"#,
    );
    assert_eq!(out, "TF");
}

/// Tests dynamic instanceof with mixed-type LHS and targets, including null targets
/// from nullable return types.
#[test]
fn test_dynamic_instanceof_mixed_targets_and_scalar_lhs() {
    let out = compile_and_run(
        r#"<?php
class User {}
class Other {}

function id(mixed $value): mixed {
    return $value;
}

function maybe(bool $flag): ?User {
    if ($flag) {
        return new User();
    }
    return null;
}

$target = id("User");
$missingTarget = id("Missing");
$objectTarget = id(new Other());
$object = id(new User());
$scalar = id(7);

echo ($object instanceof $target) ? "T" : "F";
echo ($scalar instanceof $target) ? "T" : "F";
echo ($scalar instanceof $missingTarget) ? "T" : "F";
echo ($scalar instanceof $objectTarget) ? "T" : "F";
echo (maybe(true) instanceof $target) ? "T" : "F";
echo (maybe(false) instanceof $target) ? "T" : "F";
"#,
    );
    assert_eq!(out, "TFFFTF");
}

/// Tests dynamic instanceof where the target is a parenthesized string concatenation.
#[test]
fn test_dynamic_instanceof_parenthesized_expression_target() {
    let out = compile_and_run(
        r#"<?php
class User {}
$user = new User();
$prefix = "Us";
$suffix = "er";
echo ($user instanceof ($prefix . $suffix)) ? "T" : "F";
"#,
    );
    assert_eq!(out, "T");
}

/// Tests dynamic instanceof where the target is a parenthesized class constant expression.
#[test]
fn test_dynamic_instanceof_parenthesized_class_constant_target() {
    let out = compile_and_run(
        r#"<?php
class User {}
$user = new User();
echo ($user instanceof (User::class)) ? "T" : "F";
"#,
    );
    assert_eq!(out, "T");
}

/// Tests that an uncaught invalid dynamic target terminates when the LHS is an object.
#[test]
fn test_dynamic_instanceof_invalid_target_fails_for_object_lhs() {
    let out = compile_and_run_capture_raw(
        r#"<?php
class User {}
$user = new User();
$target = 42;
echo ($user instanceof $target) ? "T" : "F";
"#,
    );
    assert!(!out.success, "program unexpectedly succeeded: {}", out.stdout);
    assert!(
        out.stdout
            .contains("Class name must be a valid object or a string"),
        "unexpected stdout: {}",
        out.stdout
    );
    assert_eq!(out.stderr, "");
}

/// Verifies that when an invalid target raises an `Error`, both the LHS and
/// the target expression are evaluated in source order before the error is raised.
#[test]
fn test_dynamic_instanceof_invalid_target_evaluates_lhs_then_target() {
    let out = compile_and_run_capture_raw(
        r#"<?php
function lhs(): int {
    echo "L";
    return 7;
}

function rhs(): int {
    echo "R";
    return 42;
}

echo (lhs() instanceof (rhs())) ? "T" : "F";
"#,
    );
    assert!(!out.success, "program unexpectedly succeeded: {}", out.stdout);
    assert!(out.stdout.starts_with("LR"), "unexpected stdout: {}", out.stdout);
    assert!(
        out.stdout
            .contains("Class name must be a valid object or a string"),
        "unexpected stdout: {}",
        out.stdout
    );
    assert_eq!(out.stderr, "");
}

/// Tests that an uncaught null dynamic target terminates the program.
#[test]
fn test_dynamic_instanceof_null_object_target_fails() {
    let out = compile_and_run_capture_raw(
        r#"<?php
class User {}

function maybe(bool $flag): ?User {
    if ($flag) {
        return new User();
    }
    return null;
}

$user = new User();
$target = maybe(false);
echo ($user instanceof $target) ? "T" : "F";
"#,
    );
    assert!(!out.success, "program unexpectedly succeeded: {}", out.stdout);
    assert!(
        out.stdout
            .contains("Class name must be a valid object or a string"),
        "unexpected stdout: {}",
        out.stdout
    );
    assert_eq!(out.stderr, "");
}

/// Tests that an uncaught invalid dynamic target terminates when the LHS is a scalar.
#[test]
fn test_dynamic_instanceof_invalid_target_fails_for_scalar_lhs() {
    let out = compile_and_run_capture_raw(
        r#"<?php
$value = 7;
$target = 42;
echo ($value instanceof $target) ? "T" : "F";
"#,
    );
    assert!(!out.success, "program unexpectedly succeeded: {}", out.stdout);
    assert!(
        out.stdout
            .contains("Class name must be a valid object or a string"),
        "unexpected stdout: {}",
        out.stdout
    );
    assert_eq!(out.stderr, "");
}

/// Invalid dynamic targets raise a catchable `Error` with PHP's diagnostic message.
#[test]
fn test_dynamic_instanceof_invalid_target_is_catchable() {
    let out = compile_and_run(
        r#"<?php
class DynamicTargetValue {}
$value = new DynamicTargetValue();
$target = 42;
try {
    echo $value instanceof $target ? "bad" : "bad";
} catch (Error $error) {
    echo $error->getMessage();
}
"#,
    );
    assert_eq!(out, "Class name must be a valid object or a string");
}

/// The class operand of `instanceof` may be any variable expression holding a class name:
/// a property of `$this`, an array element read through it, or a static property. The
/// property form failed with `Expected class or interface name after 'instanceof'`, and the
/// static form parsed only `self` and left `::$fallback` behind. Regression for #829.
#[test]
fn test_instanceof_accepts_property_element_and_static_property_targets() {
    let out = compile_and_run(
        r#"<?php
interface Shape {}
final class Square implements Shape {}
final class Circle implements Shape {}

final class Rule
{
    public static string $fallback = '';
    public array $classes = [];

    public function __construct(public string $className) { $this->classes['sq'] = Square::class; }

    public function test(mixed $value): bool
    {
        return $value instanceof $this->className;
    }

    public function testKey(mixed $value, string $key): bool
    {
        return $value instanceof $this->classes[$key];
    }

    public function testStatic(mixed $value): bool
    {
        return $value instanceof self::$fallback;
    }
}

Rule::$fallback = Circle::class;
$rule = new Rule(Shape::class);
var_dump($rule->test(new Square()));
var_dump($rule->test("not an object"));
$square = new Rule(Square::class);
var_dump($square->test(new Circle()));
var_dump($square->testKey(new Square(), 'sq'));
var_dump($square->testStatic(new Circle()));
var_dump(!$rule->test(new Circle()) || $rule->test(new Square()));
"#,
    );
    assert_eq!(
        out,
        concat!(
            "bool(true)\n",
            "bool(false)\n",
            "bool(false)\n",
            "bool(true)\n",
            "bool(true)\n",
            "bool(true)\n",
        )
    );
}

/// Regression: an `instanceof self` guard narrows the receiver to the CURRENT class, so a
/// member access on the narrowed binding must resolve against that class. The checker used to
/// record the literal name "self" as the narrowed view type, and every property read, array
/// dim, or return-type check on the narrowed binding then failed with `Undefined class: self`
/// (or `got self`) where php-src resolves fine. Covers the then-branch, guard-clause, ternary,
/// `&&`-chain, array-dim, union-param, closure, and arrow-fn shapes, plus `instanceof parent`
/// and late-static-bound `instanceof static`. Expected output verified against php-cli 8.5.
#[test]
fn test_instanceof_self_narrowing_member_access() {
    let out = compile_and_run(
        r#"<?php
class N1 {
    public array $values = [];
    public function __construct(array $values) { $this->values = $values; }
    public function thenBranch($other): string {
        if ($other instanceof self) {
            return 'T' . implode(',', $other->values);
        }
        return 'F';
    }
    public function guard($other): string {
        if (!$other instanceof self) {
            return 'F';
        }
        return 'G' . implode(',', $other->values);
    }
    public function ternary($other): string {
        return $other instanceof self ? 'Y' . implode(',', $other->values) : 'N';
    }
    public function andChain($other): string {
        return $other instanceof self && $other->values !== [] ? 'A' : 'B';
    }
    public function dim($other): string {
        if ($other instanceof self) {
            return 'D' . $other->values[0];
        }
        return 'E';
    }
}
$n = new N1([7, 8]);
echo $n->thenBranch(new N1([1])), '|', $n->thenBranch(new stdClass()), '|', $n->thenBranch(42), "\n";
echo $n->guard(new N1([2])), '|', $n->guard(null), "\n";
echo $n->ternary(new N1([3])), '|', $n->ternary('x'), "\n";
echo $n->andChain(new N1([4])), '|', $n->andChain(new N1([])), '|', $n->andChain(0), "\n";
echo $n->dim(new N1([5])), '|', $n->dim(false), "\n";

class N2 { public array $values = [9]; }
class N3 {
    public array $values = [10];
    public function union(N2|N3 $other): string {
        if ($other instanceof self) {
            return 'U' . implode(',', $other->values);
        }
        return 'V' . implode(',', $other->values);
    }
    public function closure($other): string {
        $f = function ($x): string {
            if ($x instanceof self) {
                return 'C' . implode(',', $x->values);
            }
            return 'X';
        };
        return $f($other);
    }
    public function arrow($other): string {
        $f = static fn($x): string => $x instanceof self ? 'R' . implode(',', $x->values) : 'S';
        return $f($other);
    }
}
$n3 = new N3();
echo $n3->union(new N3()), '|', $n3->union(new N2()), "\n";
echo $n3->closure(new N3()), '|', $n3->closure(new N2()), "\n";
echo $n3->arrow(new N3()), '|', $n3->arrow(new N2()), "\n";

class N4Base { public array $values = [11]; }
class N4 extends N4Base {
    public array $values = [12];
    public function viaParent(N4Base $other): string {
        if ($other instanceof parent) {
            return 'P' . implode(',', $other->values);
        }
        return 'Q';
    }
    public function viaStatic(N4Base $other): string {
        if ($other instanceof static) {
            return 'L' . implode(',', $other->values);
        }
        return 'M';
    }
}
class N4Child extends N4 {}
$n4 = new N4();
echo $n4->viaParent(new N4Base()), '|', $n4->viaParent(new N4()), "\n";
echo $n4->viaStatic(new N4()), '|', $n4->viaStatic(new N4Base()), "\n";
$child = new N4Child();
echo $child->viaStatic(new N4Child()), '|', $child->viaStatic(new N4()), "\n";
"#,
    );
    assert_eq!(
        out,
        concat!(
            "T1|F|F\n",
            "G2|F\n",
            "Y3|N\n",
            "A|B|B\n",
            "D5|E\n",
            "U10|V9\n",
            "C10|X\n",
            "R10|S\n",
            "P11|P12\n",
            "L12|M\n",
            "L12|M\n",
        )
    );
}

/// Regression: `self` inside a trait method resolves to the USING class of each flattened
/// copy, exactly like php-src. The checker used to poison the narrowed view with the literal
/// name "self" (reported once per using class), so any member access after an
/// `instanceof self` guard in a trait body failed with `Undefined class: self`. Expected
/// output verified against php-cli 8.5.
#[test]
fn test_instanceof_self_narrowing_trait_using_class() {
    let out = compile_and_run(
        r#"<?php
trait T {
    public array $values = [1];
    public function m($x): array {
        if ($x instanceof self) {
            return $x->values;
        }
        return [];
    }
}
class A { use T; }
class B { use T; }
$a = new A();
$b = new B();
var_dump($a->m($a));
var_dump($a->m($b));
var_dump($b->m($b));
echo "done\n";
"#,
    );
    assert_eq!(
        out,
        concat!(
            "array(1) {\n",
            "  [0]=>\n",
            "  int(1)\n",
            "}\n",
            "array(0) {\n",
            "}\n",
            "array(1) {\n",
            "  [0]=>\n",
            "  int(1)\n",
            "}\n",
            "done\n",
        )
    );
}

/// Regression: the flow-php Column shape — an interface declaring methods with `self`
/// return/param types, a final readonly class implementing them via the interface name, and a
/// body that guards with `!$other instanceof self` before reading `$other->values`, plus
/// `self::class` and `new self(...)`. The checker used to report `Undefined class: self` at
/// the property read after the guard. Expected output verified against php-cli 8.5.
#[test]
fn test_instanceof_self_narrowing_interface_column_shape() {
    let out = compile_and_run(
        r#"<?php
declare(strict_types=1);

interface Column {
    public function slice(int $offset, int $length): self;
    public function concat(self ...$others): self;
    public function values(): array;
}

final readonly class ScalarColumn implements Column {
    public function __construct(private array $values) {}

    public function slice(int $offset, int $length): Column {
        return $this;
    }

    public function concat(Column ...$others): Column {
        $values = $this->values;
        foreach ($others as $other) {
            if (!$other instanceof self) {
                throw new InvalidArgumentException(sprintf('%s cannot concat %s', self::class, $other::class));
            }
            $values = array_merge($values, $other->values);
        }
        return new self($values);
    }

    public function values(): array {
        return $this->values;
    }
}

$a = new ScalarColumn([1]);
$b = new ScalarColumn([2, 3]);
$c = $a->concat($b);
echo implode(',', $c->values()), "\n";
echo $c instanceof ScalarColumn ? "scene" : "miscompile", "\n";
"#,
    );
    assert_eq!(out, "1,2,3\nscene\n");
}
