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

/// Runs `source` under heap debugging and asserts its output and that no block leaked.
fn assert_clean_heap_output(source: &str, expected: &str) {
    let out = compile_and_run_with_heap_debug(source);
    assert!(out.success, "program failed: {}", out.stderr);
    assert_eq!(out.stdout, expected);
    assert!(out.stderr.contains("leak summary: clean"), "{}", out.stderr);
}

/// `new static(...$args)` spreads positional and string-keyed arrays into a variadic constructor,
/// as `new self(...$args)` does, for the called class and after a leading argument.
#[test]
fn test_new_static_unpacks_into_a_variadic_constructor() {
    assert_clean_heap_output(
        r#"<?php
class V {
    public string $v;
    public function __construct(...$a) { $this->v = json_encode($a); }
    public static function late(array $a): static { return new static(...$a); }
    public static function own(array $a): self { return new self(...$a); }
    public static function tail(array $a): static { return new static('h', ...$a); }
}
class W extends V {}
echo V::late([1, 2])->v, V::own([1, 2])->v, "\n";
echo get_class(W::late(['a', 'b'])), W::late(['a', 'b'])->v, "\n";
echo V::late(['k' => 1, 'z' => 'two'])->v, V::late([1, 'k' => 2])->v, "\n";
echo V::late([])->v, V::tail([1, 2])->v, V::tail(['k' => 1])->v, "\n";
"#,
        concat!(
            r#"[1,2][1,2]"#, "\n",
            r#"W["a","b"]"#, "\n",
            r#"{"k":1,"z":"two"}{"0":1,"k":2}"#, "\n",
            r#"[]["h",1,2]{"0":"h","k":1}"#, "\n",
        ),
    );
}

/// Unpacked and named arguments of `new static` bind the called class's own parameters first; the
/// collector keeps the rest, and missing or unknown names throw.
#[test]
fn test_new_static_unpacks_past_regular_constructor_parameters() {
    assert_clean_heap_output(
        r#"<?php
class R {
    public string $v;
    public function __construct($x, $y = 'dy', ...$rest) {
        $this->v = json_encode([$x, $y]) . json_encode($rest);
    }
    public static function late(array $a): static { return new static(...$a); }
    public static function named(): static { return new static(y: 4, x: 1); }
}
class Swapped extends R {
    public function __construct($y, $x = 'dx', ...$more) {
        $this->v = 'S' . json_encode([$y, $x]) . json_encode($more);
    }
}
class Lit extends R {
    public static function literal(): static { return new static(...[1, 2, 3], ...['k' => 4]); }
}
class Plain extends R {
    public function __construct($y, $x = 'dx') { $this->v = 'P' . json_encode([$y, $x]); }
}
foreach ([[1], [1, 2], [1, 2, 3, 4], ['y' => 2, 'x' => 1], [1, 'y' => 2, 'k' => 3], ['k' => 9, 'x' => 1]] as $args) {
    echo R::late($args)->v, "\n";
}
echo Swapped::late([1, 2, 3])->v, Swapped::late(['x' => 1, 'y' => 2, 'k' => 3])->v, "\n";
echo Plain::late(['x' => 1, 'y' => 2])->v, "\n";
echo R::named()->v, Swapped::named()->v, Lit::literal()->v, "\n";
try { R::late(['y' => 1]); } catch (ArgumentCountError $e) { echo "missing\n"; }
try { Plain::late(['y' => 1, 'k' => 2]); } catch (Error $e) { echo $e->getMessage(), "\n"; }
"#,
        concat!(
            r#"[1,"dy"][]"#, "\n",
            r#"[1,2][]"#, "\n",
            r#"[1,2][3,4]"#, "\n",
            r#"[1,2][]"#, "\n",
            r#"[1,2]{"k":3}"#, "\n",
            r#"[1,"dy"]{"k":9}"#, "\n",
            r#"S[1,2][3]S[2,1]{"k":3}"#, "\n",
            r#"P[2,1]"#, "\n",
            r#"[1,4][]S[4,1][][1,2]{"0":3,"k":4}"#, "\n",
            r#"missing"#, "\n",
            r#"Unknown named parameter $k"#, "\n",
        ),
    );
}

/// Typed collectors receive packed, coerced elements, and a collector can be forwarded with `...$r`
/// to the parent constructor whether or not it kept string keys.
#[test]
fn test_new_static_unpacks_into_typed_and_forwarded_collectors() {
    assert_clean_heap_output(
        r#"<?php
class Ints {
    public $v;
    public function __construct(int $first, int ...$rest) {
        $sum = 0;
        foreach ($rest as $n) { $sum += $n; }
        $this->v = $first . '/' . $sum . '/' . count($rest) . '/' . json_encode($rest);
    }
    public static function late(array $a): static { return new static(...$a); }
}
class Strs {
    public $v;
    public function __construct(string ...$parts) { $this->v = implode('-', $parts); }
    public static function late(array $a): static { return new static(...$a); }
}
class Floats {
    public $v;
    public function __construct(float ...$parts) { $s = 0.0; foreach ($parts as $p) { $s += $p; } $this->v = $s; }
    public static function late(array $a): static { return new static(...$a); }
}
class Fwd extends Ints {
    public function __construct(int ...$all) { parent::__construct(7, ...$all); }
}
class Base {
    public $v;
    public function __construct(...$r) {
        $o = '';
        foreach ($r as $k => $x) { $o .= $k . '=' . $x . ';'; }
        $this->v = $o . count($r);
    }
}
class Kid extends Base {
    public function __construct($q, ...$r) { parent::__construct(...$r); $this->v .= $q; }
    public static function late(array $a): static { return new static(...$a); }
}
function make(string $c, array $a) { return new $c(...$a); }
echo Ints::late([1, 2, '3', 4])->v, ' ', Ints::late([1])->v, ' ', Fwd::late([2, 3])->v, "\n";
echo Strs::late(['a', 'b' . count([1]), 5])->v, ' ', Floats::late([1.5, 2])->v, "\n";
echo Kid::late(['p', 'q', 'r'])->v, ' ', Kid::late(['p', 'k' => 'q'])->v, "\n";
echo make('Ints', [1, 2, 3])->v, ' ', make('Kid', ['p', 'q'])->v, "\n";
"#,
        concat!(
            r#"1/9/3/[2,3,4] 1/0/0/[] 7/5/2/[2,3]"#, "\n",
            r#"a-b1-5 3.5"#, "\n",
            r#"0=q;1=r;2p k=q;1p"#, "\n",
            r#"1/5/2/[2,3] 0=q;1p"#, "\n",
        ),
    );
}
