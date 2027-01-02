//! Purpose:
//! Integration or regression tests for end-to-end codegen coverage of static class features, including class class named, class class namespaced, and class class self inside method.
//!
//! Called from:
//! - `cargo test` through Rust's test harness.
//!
//! Key details:
//! - Inline PHP fixtures are compiled to native binaries and assertions compare stdout or expected failures.

use crate::support::*;

// --- ::class magic constant ---

/// Verifies `ClassName::class` resolves to the unqualified class name `C`.
#[test]
fn test_class_class_named() {
    let out = compile_and_run(
        "<?php class C { public int $x = 0; } echo C::class;",
    );
    assert_eq!(out, "C");
}

/// Verifies `ClassName::class` inside a namespace resolves to the fully-qualified name `App\C`.
#[test]
fn test_class_class_namespaced() {
    let out = compile_and_run(
        "<?php namespace App; class C { public int $x = 0; } echo C::class;",
    );
    assert_eq!(out, "App\\C");
}

/// Verifies `self::class` inside a method resolves to the lexical (defining) class `C`, not the runtime-called subclass.
#[test]
fn test_class_class_self_inside_method() {
    let out = compile_and_run(
        "<?php\nclass C {\n    public static function name() { return self::class; }\n}\necho C::name();\n",
    );
    assert_eq!(out, "C");
}

/// Verifies `parent::class` inside a child class resolves to the parent class `Base`.
#[test]
fn test_class_class_parent_inside_child() {
    let out = compile_and_run(
        "<?php\nclass Base { public int $x = 0; }\nclass Child extends Base {\n    public static function parent_name() { return parent::class; }\n}\necho Child::parent_name();\n",
    );
    assert_eq!(out, "Base");
}

/// Verifies `static::class` uses late static binding — resolves to the runtime class `Child` even when called from base method.
#[test]
fn test_class_class_static_uses_late_static_binding() {
    let out = compile_and_run(
        "<?php\nclass Base {\n    public static function name() { return static::class; }\n}\nclass Child extends Base {}\necho Child::name();\n",
    );
    assert_eq!(out, "Child");
}

/// Verifies `::class` can be used in string concatenation expressions.
#[test]
fn test_class_class_concat_in_message() {
    let out = compile_and_run(
        "<?php class Logger { public int $x = 0; } echo \"From: \" . Logger::class;",
    );
    assert_eq!(out, "From: Logger");
}

/// Verifies `$object::class` returns the object's fully-qualified runtime class name.
#[test]
fn test_object_class_name_returns_runtime_fqn() {
    let out = compile_and_run(
        "<?php namespace App; class Pluto {} $pippo = new Pluto(); echo $pippo::class;",
    );
    assert_eq!(out, "App\\Pluto");
}

/// Verifies `$object::class` reads the concrete subclass even when the expression is typed as its base class.
#[test]
fn test_object_class_name_preserves_concrete_subclass() {
    let out = compile_and_run(
        "<?php class Base {} class Child extends Base {} function pick(bool $base): Base { return $base ? new Base() : new Child(); } echo pick(false)::class;",
    );
    assert_eq!(out, "Child");
}

/// Verifies `::class` accepts object-only unions and dispatches using the selected runtime object.
#[test]
fn test_object_class_name_accepts_object_union() {
    let out = compile_and_run(
        "<?php class Left {} class Right {} function pick(bool $left): Left|Right { return $left ? new Left() : new Right(); } echo pick(false)::class;",
    );
    assert_eq!(out, "Right");
}

/// Verifies an object-valued expression before `::class` is evaluated exactly once.
#[test]
fn test_object_class_name_evaluates_receiver_once() {
    let out = compile_and_run(
        "<?php class Probe {} function make_probe(): Probe { echo 'once|'; return new Probe(); } echo make_probe()::class;",
    );
    assert_eq!(out, "once|Probe");
}

/// Verifies `$value::class` on a `mixed` receiver is a runtime dynamic fetch, not a compile
/// error: php-src compiles it and answers the object's runtime class name, so the checker must
/// not refuse `mixed`. Covers the two shapes the flow-php vendor tree hits — a `mixed`
/// parameter and a `foreach` array element (inferred `mixed`).
#[test]
fn test_object_class_name_accepts_mixed_receiver() {
    let out = compile_and_run(
        r#"<?php
class Base {}
class Child extends Base {}
function nameOf(mixed $v): string { return $v::class; }
echo nameOf(new Base()), "\n";
echo nameOf(new Child()), "\n";
$rules = [new Base(), new Child()];
foreach ($rules as $rule) { echo $rule::class, "\n"; }
"#,
    );
    assert_eq!(out, "Base\nChild\nBase\nChild\n");
}

/// Verifies `$value::class` on a `mixed` receiver holding a non-object throws PHP's exact
/// runtime `TypeError`, naming the value's type — and a boolean by its value (`true`/`false`),
/// never `bool` (verified against php-src 8.5.10). Guards the boxed-Mixed runtime lookup the
/// checker now reaches for `mixed`, including the boolean arm of `emit_mixed_object_class_name`.
#[test]
fn test_object_class_name_mixed_non_object_type_errors() {
    let out = compile_and_run(
        r#"<?php
function nameOf(mixed $v): string { return $v::class; }
foreach ([42, 1.5, 'str', true, false, null, [1], ['a' => 1]] as $case) {
    try { echo nameOf($case), "\n"; } catch (TypeError $e) { echo $e->getMessage(), "\n"; }
}
$res = fopen('php://memory', 'r');
try { echo nameOf($res), "\n"; } catch (TypeError $e) { echo $e->getMessage(), "\n"; }
try { echo nameOf(function () {}), "\n"; } catch (TypeError $e) { echo $e->getMessage(), "\n"; }
"#,
    );
    assert_eq!(
        out,
        r#"Cannot use "::class" on int
Cannot use "::class" on float
Cannot use "::class" on string
Cannot use "::class" on true
Cannot use "::class" on false
Cannot use "::class" on null
Cannot use "::class" on array
Cannot use "::class" on array
Cannot use "::class" on resource
Closure
"#
    );
}

// --- new self() / new static() / new parent() ---

/// Verifies `new self()` inside a static method returns an instance of the lexical (defining) class `Box` and that fields are accessible.
#[test]
fn test_new_self_returns_instance_of_lexical_class() {
    let out = compile_and_run(
        "<?php\nclass Box {\n    public string $label = \"hello\";\n    public static function make(): Box { return new self(); }\n}\n$b = Box::make();\necho $b->label;\n",
    );
    assert_eq!(out, "hello");
}

/// Verifies `new static()` uses late static binding — returns an instance of the runtime-called class `Child` when called via `Child::make()`.
#[test]
fn test_new_static_returns_instance_of_called_class() {
    let out = compile_and_run(
        "<?php\nclass Base {\n    public static function make(): Base { return new static(); }\n    public function name(): string { return self::class; }\n}\nclass Child extends Base {\n    public function name(): string { return self::class; }\n}\n$b = Child::make();\necho $b->name();\n",
    );
    assert_eq!(out, "Child");
}

/// Verifies a static child override may narrow a parent-class return to `static`.
#[test]
fn test_static_override_covariant_self_return() {
    let out = compile_and_run(
        "<?php class Base { public static function make(): Base { return new static(); } } class Child extends Base { public static function make(): static { return new static(); } } echo Child::make() instanceof Child ? 'ok' : 'no';",
    );
    assert_eq!(out, "ok");
}

/// Verifies `new parent()` inside a child class returns an instance of the parent class `Base`.
#[test]
fn test_new_parent_returns_instance_of_parent_class() {
    let out = compile_and_run(
        "<?php\nclass Base {\n    public string $tag = \"base\";\n}\nclass Child extends Base {\n    public static function makeBase(): Base { return new parent(); }\n}\n$b = Child::makeBase();\necho $b->tag;\n",
    );
    assert_eq!(out, "base");
}

/// Verifies `new self`, `new static`, and `new parent` work without constructor parentheses.
#[test]
fn test_new_relative_receivers_without_constructor_parentheses() {
    let out = compile_and_run(
        "<?php\nclass Base {\n    public function who(): string { return \"base\"; }\n    public static function makeStatic() { return new static; }\n}\nclass Child extends Base {\n    public function who(): string { return \"child\"; }\n    public static function makeSelf() { return new self; }\n    public static function makeParent() { return new parent; }\n}\necho Child::makeSelf()->who(), \"|\", Child::makeStatic()->who(), \"|\", Child::makeParent()->who();\n",
    );
    assert_eq!(out, "child|child|base");
}

/// Verifies `new self()` passes constructor arguments correctly.
#[test]
fn test_new_self_with_constructor_args() {
    let out = compile_and_run(
        "<?php\nclass Greeter {\n    public string $name;\n    public function __construct(string $n) { $this->name = $n; }\n    public static function make(string $n): Greeter { return new self($n); }\n}\n$g = Greeter::make(\"Alice\");\necho $g->name;\n",
    );
    assert_eq!(out, "Alice");
}

// --- Static closures ---

/// Verifies static anonymous functions (closures) can be created and invoked with positional arguments.
#[test]
fn test_static_closure_runs() {
    let out = compile_and_run(
        "<?php $f = static function($a, $b) { return $a + $b; }; echo $f(3, 4);",
    );
    assert_eq!(out, "7");
}

/// Verifies static arrow functions (fn) can be created and invoked.
#[test]
fn test_static_arrow_function_runs() {
    let out = compile_and_run("<?php $g = static fn($x) => $x * 2; echo $g(5);");
    assert_eq!(out, "10");
}

/// `new static(...)` pads omitted constructor defaults and gathers variadic arguments, as
/// `new self()` and a named `new Child()` already did: one default omitted, several omitted,
/// a variadic constructor with and without arguments, and a named argument. It failed with
/// `dynamic object construction for Tagged without EIR-lowered candidates`, because the
/// padding thunks were only generated for `new $class()` sites. Regression for #797.
#[test]
fn test_new_static_pads_omitted_constructor_defaults() {
    let out = compile_and_run(
        r#"<?php
class Tagged {
    public function __construct(private int $tag = 5) {}
    public static function make(): static { return new static(); }
    public function tag(): int { return $this->tag; }
}
class SubTagged extends Tagged {}
echo SubTagged::make()->tag(), "\n";
echo Tagged::make()->tag(), "\n";

class Pair {
    public function __construct(public int $a = 1, public int $b = 2) {}
    public static function one(int $a): static { return new static($a); }
    public static function none(): static { return new static(); }
}
class SubPair extends Pair {}
$p = SubPair::one(9);
echo get_class($p), " ", $p->a, ",", $p->b, "\n";
$q = Pair::none();
echo $q->a, ",", $q->b, "\n";

class Bag {
    public array $items;
    public function __construct(int ...$items) { $this->items = $items; }
    public static function of(int $x): static { return new static($x, $x + 1, $x + 2); }
    public static function empty(): static { return new static(); }
}
class SubBag extends Bag {}
echo count(SubBag::of(3)->items), " ", array_sum(SubBag::of(3)->items), "\n";
echo count(SubBag::empty()->items), "\n";

class Named {
    public function __construct(public string $label = "default", public int $n = 0) {}
    public static function labelled(): static { return new static(label: "x"); }
}
class SubNamed extends Named {}
$n = SubNamed::labelled();
echo $n->label, " ", $n->n, "\n";
for ($i = 0; $i < 20; $i++) { $t = SubTagged::make(); }
echo $t->tag(), "\n";
"#,
    );
    assert_eq!(
        out,
        concat!(
            "5\n",
            "5\n",
            "SubPair 9,2\n",
            "1,2\n",
            "3 12\n",
            "0\n",
            "x 0\n",
            "5\n",
        )
    );
}
